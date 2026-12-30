use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use relay_agent_host::{
    running_agent_host_processes, verify_agent_host_pack, AgentHostExportOptions,
    AgentHostImportOptions, AgentHostImportReport, AgentHostPaths, AgentHostProjectTree,
    AgentHostStore,
};
use relay_core::{AgentId, DiscoveryContext, ProjectSummary};
use relay_engine::Engine;
use std::fs;
use std::path::PathBuf;

#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(Parser, Debug)]
#[command(
    name = "sessionrelay",
    version,
    about = "Local-first agent session portability (scan, export, handoff, verify, L0 restore)"
)]
struct Cli {
    /// Override the Claude Code config root (default: CLAUDE_CONFIG_DIR or ~/.claude).
    #[arg(long, global = true, value_name = "DIR")]
    claude_home: Option<PathBuf>,

    /// Override the Pi sessions root (default: PI_CODING_AGENT_SESSION_DIR or ~/.pi/agent/sessions).
    #[arg(long, global = true, value_name = "DIR")]
    pi_home: Option<PathBuf>,

    /// Override the DeepSeek Harness home root (default: DSH_HOME or ~/.dsh).
    #[arg(long, global = true, value_name = "DIR")]
    dsh_home: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Show discovered storage roots and the adapters available in this build.
    Doctor,
    /// List sessions in the discovered local stores.
    Scan {
        /// Limit to one agent, for example claude-code, pi, or dsh.
        #[arg(long)]
        agent: Option<AgentId>,
        /// Emit the full ScanReport as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Read one session and write a checksummed .relaypack archive.
    Export {
        #[arg(long)]
        agent: AgentId,
        #[arg(long)]
        id: String,
        #[arg(long, short)]
        output: PathBuf,
    },
    /// Generate a Markdown handoff from a session.
    Handoff {
        #[arg(long)]
        agent: AgentId,
        #[arg(long)]
        id: String,
        /// Human-readable target name included in the handoff header.
        #[arg(long, default_value = "another agent")]
        to: String,
        /// Include the complete conversation instead of the most recent turns.
        #[arg(long)]
        full: bool,
        /// Write Markdown here instead of printing it to stdout.
        #[arg(long, short)]
        output: Option<PathBuf>,
    },
    /// Print the manifest of a .relaypack archive.
    Inspect { pack: PathBuf },
    /// Verify every checksum in a .relaypack archive.
    Verify { pack: PathBuf },
    /// Preview or apply an L0 native restore. Supported targets: claude-code, pi.
    Import {
        #[arg(long)]
        to: AgentId,
        pack: PathBuf,
        /// Actually write to the target. Without this flag the command is a dry run.
        #[arg(long)]
        apply: bool,
        /// Back up conflicting target files, then replace them.
        #[arg(long)]
        force: bool,
        /// Emit the plan and receipt as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Inspect and export source projects as multi-session .relaypack archives.
    Project {
        #[command(subcommand)]
        command: ProjectCommand,
    },
    /// Inspect VS Code Agent Host projects and their session/peer-chat trees.
    AgentHost {
        #[command(subcommand)]
        command: AgentHostCommand,
    },
}

#[derive(Subcommand, Debug)]
enum ProjectCommand {
    /// List source projects across the discovered adapters.
    List {
        /// Limit to one agent, for example dsh or claude-code.
        #[arg(long)]
        agent: Option<AgentId>,
        /// Emit the project list as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Export all sessions of one source project into a multi-session pack.
    Export {
        /// Source agent, for example dsh or claude-code.
        #[arg(long)]
        agent: AgentId,
        /// Source project path, as printed by `project list`.
        #[arg(long)]
        project: String,
        #[arg(long, short)]
        output: PathBuf,
    },
}

#[derive(Subcommand, Debug)]
enum AgentHostCommand {
    /// List projects discovered in VS Code's Agent Host catalog.
    Projects {
        /// Override the VS Code User directory, normally %APPDATA%\Code\User.
        #[arg(long)]
        code_user_dir: Option<PathBuf>,
        /// Emit project summaries as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Show one project's sessions and visible default/peer chats.
    Tree {
        /// Project path, file URI, or a unique project title.
        #[arg(long)]
        project: String,
        /// Override the VS Code User directory, normally %APPDATA%\Code\User.
        #[arg(long)]
        code_user_dir: Option<PathBuf>,
        /// Emit the complete tree as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Export a project's Agent Host sessions, native transcripts, and metadata.
    Export {
        /// Project path, file URI, or a unique project title.
        #[arg(long)]
        project: String,
        /// Destination .relaypack file. Must not already exist.
        #[arg(long, short)]
        output: PathBuf,
        /// Also include external (auto-discovered provider) sessions in the same project.
        #[arg(long)]
        include_external: bool,
        /// Override the VS Code User directory, normally %APPDATA%\Code\User.
        #[arg(long)]
        code_user_dir: Option<PathBuf>,
    },
    /// Verify that every file listed in an Agent Host project pack is present and intact.
    Verify {
        pack: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Plan or apply importing an Agent Host project pack into this machine.
    Import {
        /// The .relaypack generated by `agent-host export`.
        pack: PathBuf,
        /// The project path on this machine that the source project path maps to.
        #[arg(long)]
        target_project: PathBuf,
        /// Write only after validating and backing up. Without this flag the command is a read-only plan.
        #[arg(long)]
        apply: bool,
        /// Backups directory. Defaults to <Code root>/SessionRelay/backups.
        #[arg(long)]
        backup_root: Option<PathBuf>,
        /// Override the target VS Code User directory, normally %APPDATA%\Code\User.
        #[arg(long)]
        code_user_dir: Option<PathBuf>,
        /// Allow applying while VS Code / copilot-runtime is still running. Not recommended.
        #[arg(long)]
        allow_running: bool,
        /// Emit the plan/report as JSON.
        #[arg(long)]
        json: bool,
    },
}

fn context(cli: &Cli) -> DiscoveryContext {
    let mut ctx = DiscoveryContext::from_env();
    if let Some(root) = &cli.claude_home {
        ctx.overrides.claude = Some(root.clone());
    }
    if let Some(root) = &cli.pi_home {
        ctx.overrides.pi = Some(root.clone());
    }
    if let Some(root) = &cli.dsh_home {
        ctx.overrides.deepseek_harness = Some(root.clone());
    }
    ctx
}

fn format_time(value: Option<chrono::DateTime<chrono::Utc>>) -> String {
    value
        .map(|value| value.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_else(|| "-".to_string())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let ctx = context(&cli);
    let engine = Engine::new();

    match cli.command {
        Command::Doctor => doctor(&engine, &ctx),
        Command::Scan { agent, json } => scan(&engine, &ctx, agent, json),
        Command::Export { agent, id, output } => export(&engine, &ctx, agent, &id, &output),
        Command::Handoff {
            agent,
            id,
            to,
            full,
            output,
        } => handoff(&engine, &ctx, agent, &id, &to, full, output),
        Command::Inspect { pack } => inspect(&engine, &pack),
        Command::Verify { pack } => verify(&engine, &pack),
        Command::Import {
            to,
            pack,
            apply,
            force,
            json,
        } => import(&engine, &ctx, to, &pack, force, apply, json),
        Command::Project { command } => project(&engine, &ctx, command),
        Command::AgentHost { command } => agent_host(&cli.claude_home, command),
    }
}

fn project(engine: &Engine, ctx: &DiscoveryContext, command: ProjectCommand) -> Result<()> {
    match command {
        ProjectCommand::List { agent, json } => {
            let projects = engine.list_projects(ctx, agent);
            project_list(&projects, json)
        }
        ProjectCommand::Export {
            agent,
            project,
            output,
        } => {
            let result = engine.export_project(ctx, agent, &project, &output)?;
            println!(
                "Exported {} project {} ({} session(s)).",
                result.agent.as_str(),
                result.project.title,
                result.sessions
            );
            println!("Project: {}", project);
            println!("Archive: {}", result.archive_path.display());
            println!("Archive payload size: {} bytes", result.size_bytes);
            Ok(())
        }
    }
}

fn project_list(projects: &[ProjectSummary], json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(projects)?);
        return Ok(());
    }
    if projects.is_empty() {
        println!("No source projects found.");
        return Ok(());
    }
    println!(
        "{:20} {:>8}  {:19}  PROJECT",
        "AGENT", "SESSIONS", "UPDATED"
    );
    for project in projects {
        println!(
            "{:20} {:>8}  {:19}  {}",
            project.agent.as_str(),
            project.session_count,
            format_time(project.updated_at),
            project.path.as_deref().unwrap_or(project.title.as_str())
        );
    }
    Ok(())
}

fn agent_host_store(
    claude_home: &Option<PathBuf>,
    code_user_dir: Option<PathBuf>,
) -> AgentHostStore {
    let mut paths = match code_user_dir {
        Some(user_dir) => AgentHostPaths::from_code_user_dir(user_dir),
        None => AgentHostPaths::from_env(),
    };
    if let Some(claude_home) = claude_home {
        paths.claude_home = claude_home.clone();
    }
    AgentHostStore::new(paths)
}

fn agent_host(claude_home: &Option<PathBuf>, command: AgentHostCommand) -> Result<()> {
    match command {
        AgentHostCommand::Projects {
            code_user_dir,
            json,
        } => {
            let store = agent_host_store(claude_home, code_user_dir);
            let projects = store.list_projects()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&projects)?);
                return Ok(());
            }
            println!(
                "Agent Host database: {} (schema v{})",
                store.paths().agent_host_db().display(),
                store.schema_version()?
            );
            if projects.is_empty() {
                println!("No Agent Host projects found.");
                return Ok(());
            }
            println!("Projects: {}", projects.len());
            for project in projects {
                let path = project
                    .project_path
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| "(no working directory)".to_string());
                println!(
                    "- {} | {} | sessions {} (internal {}, external {}) | visible chats {} / all {}",
                    project.title,
                    path,
                    project.session_count,
                    project.internal_session_count,
                    project.external_session_count,
                    project.visible_chat_count,
                    project.all_chat_count
                );
            }
            Ok(())
        }
        AgentHostCommand::Tree {
            project,
            code_user_dir,
            json,
        } => {
            let store = agent_host_store(claude_home, code_user_dir);
            let tree = store.project_tree_for(&project)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&tree)?);
            } else {
                print_agent_host_tree(&tree);
            }
            Ok(())
        }
        AgentHostCommand::Export {
            project,
            output,
            include_external,
            code_user_dir,
        } => {
            let store = agent_host_store(claude_home, code_user_dir);
            let report = store.export_project(
                &project,
                &output,
                &AgentHostExportOptions { include_external },
            )?;
            println!("Exported: {}", report.output.display());
            println!(
                "Format: {} · sessions {} · visible chats {} / all {}",
                report.format,
                report.session_count,
                report.visible_chat_count,
                report.all_chat_count
            );
            println!(
                "Files: {} · content {} bytes · archive {} bytes",
                report.file_count, report.total_file_bytes, report.archive_bytes
            );
            for warning in report.warnings {
                eprintln!("warning: {warning}");
            }
            Ok(())
        }
        AgentHostCommand::Verify { pack, json } => {
            let verification = verify_agent_host_pack(&pack)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&verification)?);
            } else {
                println!(
                    "Pack OK: {} · {} files · {} sessions · {} bytes",
                    verification.format,
                    verification.files_checked,
                    verification.sessions,
                    verification.total_bytes
                );
            }
            Ok(())
        }
        AgentHostCommand::Import {
            pack,
            target_project,
            apply,
            backup_root,
            code_user_dir,
            allow_running,
            json,
        } => {
            if apply && !allow_running {
                let processes = running_agent_host_processes();
                if !processes.is_empty() {
                    bail!(
                        "VS Code / Agent Host processes are still running ({}). Close all VS Code windows (and copilot-runtime) first, or pass --allow-running if you understand the risk.",
                        processes.join(", ")
                    );
                }
            }
            let store = agent_host_store(claude_home, code_user_dir);
            let report = store.import_project(
                &pack,
                &AgentHostImportOptions {
                    target_project_path: target_project,
                    apply,
                    backup_root,
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print_import_report(&report);
            }
            if !report.ready {
                bail!(
                    "import plan has {} conflict(s); nothing was written. Resolve them and retry.",
                    report.conflicts.len()
                );
            }
            if apply && !report.applied {
                bail!("import did not complete");
            }
            Ok(())
        }
    }
}

fn print_import_report(report: &AgentHostImportReport) {
    let mode = if report.applied {
        "APPLIED"
    } else if report.ready {
        "DRY-RUN READY"
    } else {
        "PLAN BLOCKED"
    };
    println!("Agent Host import: {mode}");
    println!("Pack: {}", report.pack.display());
    println!("Format: {}", report.format);
    println!("Source project: {}", report.source_project_path.display());
    println!("Target project: {}", report.target_project_path.display());
    println!(
        "Target Agent Host DB: {}",
        report.target_agent_host_db.display()
    );
    println!("Target state DB: {}", report.target_state_db.display());
    println!(
        "Sessions: {} · visible chats: {} · all chats: {}",
        report.sessions, report.visible_chats, report.all_chats
    );
    println!(
        "Session data: {} dirs · {} files · {} SQLite databases",
        report.session_data_dirs, report.session_data_files, report.session_data_dbs
    );
    println!(
        "Claude transcripts: {} · cached sessions: {}",
        report.transcript_files, report.cache_entries
    );
    if !report.central_rows.is_empty() {
        let rows = report
            .central_rows
            .iter()
            .map(|(table, count)| format!("{table}={count}"))
            .collect::<Vec<_>>()
            .join(", ");
        println!("Central rows: {rows}");
    }
    println!(
        "Target session data directories: {}",
        report.target_session_data_dirs.len()
    );
    for directory in &report.target_claude_project_dirs {
        println!("Target Claude project dir: {}", directory.display());
    }
    for conflict in &report.conflicts {
        eprintln!("conflict: {conflict}");
    }
    for warning in &report.warnings {
        eprintln!("warning: {warning}");
    }
    if let Some(backup) = &report.backup_dir {
        println!("Backup: {}", backup.display());
    }
    if let Some(verification) = &report.verification {
        println!(
            "Verification: sessions={} chats={} cache_entries={} session_data_files={} session_dbs={} transcripts={}",
            verification.sessions_found,
            verification.chats_found,
            verification.cache_entries_found,
            verification.session_data_files_checked,
            verification.session_db_files_checked,
            verification.transcript_files_checked
        );
        if verification.passed() {
            println!("Verification passed.");
        }
        for issue in &verification.issues {
            eprintln!("verification issue: {issue}");
        }
    }
    if !report.applied && report.ready {
        println!("This was a dry run. Re-run with --apply to write (VS Code must be closed).");
    }
}

fn print_agent_host_tree(tree: &AgentHostProjectTree) {
    println!("Project: {}", tree.project.title);
    println!(
        "Path: {}",
        tree.project
            .project_path
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "(no working directory)".to_string())
    );
    println!(
        "Sessions: {} (internal {}, external {}) · visible chats {} / all {}",
        tree.project.session_count,
        tree.project.internal_session_count,
        tree.project.external_session_count,
        tree.project.visible_chat_count,
        tree.project.all_chat_count
    );
    for session in &tree.sessions {
        let external = if session.external { " [external]" } else { "" };
        println!(
            "- {}{} · {} · visible chats {} / all {}",
            session.title,
            external,
            session.uri,
            session.visible_chat_count,
            session.all_chat_count
        );
        for chat in session.chats.iter().filter(|chat| chat.visible) {
            let kind = chat.kind.as_deref().unwrap_or("chat");
            let title = chat.title.as_deref().unwrap_or("(untitled)");
            let sdk = chat
                .provider_session_id
                .as_deref()
                .map(|id| format!(" · sdk {id}"))
                .unwrap_or_default();
            println!("    {}: {}{}", kind, title, sdk);
        }
    }
}

fn doctor(engine: &Engine, ctx: &DiscoveryContext) -> Result<()> {
    let supported = engine
        .supported_agents()
        .iter()
        .map(|agent| agent.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    println!("Read adapters in this build: {supported}");
    let profiles = engine.discover_profiles(ctx);
    if profiles.is_empty() {
        println!("No supported agent storage roots found.");
        return Ok(());
    }
    for profile in profiles {
        let scan = engine.scan_agent(ctx, profile.agent);
        println!(
            "- {} [{}] root={} readable={} writable={} sessions={}",
            profile.agent,
            profile.label,
            profile.root.display(),
            profile.readable,
            profile.writable,
            scan.sessions.len()
        );
    }
    Ok(())
}

fn scan(engine: &Engine, ctx: &DiscoveryContext, agent: Option<AgentId>, json: bool) -> Result<()> {
    let report = match agent {
        Some(agent) => engine.scan_agent(ctx, agent),
        None => engine.scan_all(ctx),
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    println!(
        "Found {} session(s) across {} profile(s).",
        report.sessions.len(),
        report.profiles.len()
    );
    if !report.diagnostics.is_empty() {
        println!("{} diagnostic(s):", report.diagnostics.len());
        for diagnostic in &report.diagnostics {
            println!("  [!] {}: {}", diagnostic.code, diagnostic.message);
        }
    }
    if !report.sessions.is_empty() {
        println!(
            "{:<13} {:<38} {:<20} {:>5} {:>5}  TITLE",
            "AGENT", "SESSION ID", "UPDATED", "TURNS", "TOOLS"
        );
        for session in &report.sessions {
            println!(
                "{:<13} {:<38} {:<20} {:>5} {:>5}  {}",
                session.agent.as_str(),
                session.id,
                format_time(session.updated_at),
                session.turns,
                session.tools,
                session.title
            );
        }
    }
    Ok(())
}

fn export(
    engine: &Engine,
    ctx: &DiscoveryContext,
    agent: AgentId,
    id: &str,
    output: &PathBuf,
) -> Result<()> {
    let result = engine.export_session(ctx, agent, id, output)?;
    println!(
        "Exported {} session {} ({})",
        agent, result.session_id, result.title
    );
    println!("Archive: {}", result.archive_path.display());
    println!("Archive payload size: {} bytes", result.size_bytes);
    Ok(())
}

fn handoff(
    engine: &Engine,
    ctx: &DiscoveryContext,
    agent: AgentId,
    id: &str,
    target: &str,
    full: bool,
    output: Option<PathBuf>,
) -> Result<()> {
    let (summary, text) = engine.handoff(ctx, agent, id, target, full)?;
    if let Some(path) = output {
        if path.exists() {
            bail!(
                "refusing to overwrite existing handoff file: {}",
                path.display()
            );
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, text)?;
        println!(
            "Wrote handoff for {} ({}) to {}",
            summary.id,
            summary.title,
            path.display()
        );
    } else {
        print!("{text}");
    }
    Ok(())
}

fn inspect(engine: &Engine, pack: &PathBuf) -> Result<()> {
    let manifest = engine
        .inspect_archive(pack)
        .with_context(|| format!("reading {}", pack.display()))?;
    println!("{}", serde_json::to_string_pretty(&manifest)?);
    Ok(())
}

fn verify(engine: &Engine, pack: &PathBuf) -> Result<()> {
    let report = engine
        .verify_archive(pack)
        .with_context(|| format!("verifying {}", pack.display()))?;
    println!(
        "OK: format={} generator={} sessions={} files_checked={}",
        report.format, report.generator, report.sessions, report.files_checked
    );
    Ok(())
}

fn import(
    engine: &Engine,
    ctx: &DiscoveryContext,
    to: AgentId,
    pack: &PathBuf,
    force: bool,
    apply: bool,
    json: bool,
) -> Result<()> {
    let plan = match to {
        AgentId::ClaudeCode => engine.plan_claude_import(pack, ctx, force)?,
        AgentId::Pi => engine.plan_pi_import(pack, ctx, force)?,
        other => {
            bail!("this build can only apply L0 native restores to claude-code or pi, not {other}");
        }
    };
    if json && !apply {
        println!("{}", serde_json::to_string_pretty(&plan)?);
    } else {
        print_plan(&plan);
    }
    if !apply {
        println!("\nDry run only. Re-run with --apply to write the plan.");
        return Ok(());
    }
    if !plan.can_apply {
        bail!(
            "import plan has {} unresolved conflict(s); re-plan with --force to back up and replace",
            plan.conflicts.len()
        );
    }
    let receipt = match to {
        AgentId::Pi => engine.apply_pi_import(&plan)?,
        _ => engine.apply_claude_import(&plan)?,
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&receipt)?);
    } else {
        println!("\nImport applied.");
        println!("Session: {}", receipt.session_id);
        println!("Target: {}", receipt.target_path.display());
        println!(
            "Files written: {} · backups: {}",
            receipt.files_written,
            receipt.backups.len()
        );
        println!("Verified by re-reading the target: {}", receipt.verified);
    }
    Ok(())
}

fn print_plan(plan: &relay_engine::ImportPlan) {
    println!("Import plan (L0 native restore)");
    println!("  Archive: {}", plan.archive.display());
    println!("  Source: {} ({})", plan.source_session_id, plan.title);
    println!(
        "  Target: {} at {}",
        plan.target_agent,
        plan.target_root.display()
    );
    println!("  CWD: {}", plan.cwd);
    println!("  Method: {}", plan.method);
    println!("  Operations:");
    for operation in &plan.operations {
        println!(
            "    - {:?}: {} -> {}",
            operation.role,
            operation.archive_path,
            operation.target_path.display()
        );
        if let Some(backup) = &operation.backup_path {
            println!("      backup -> {}", backup.display());
        }
    }
    if plan.conflicts.is_empty() {
        println!("  Conflicts: none");
    } else {
        println!("  Conflicts:");
        for conflict in &plan.conflicts {
            println!("    - {}", conflict.display());
        }
    }
    if !plan.warnings.is_empty() {
        println!("  Warnings:");
        for warning in &plan.warnings {
            println!("    - {warning}");
        }
    }
    println!("  Can apply: {} (force={})", plan.can_apply, plan.force);
}
