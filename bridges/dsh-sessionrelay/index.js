import fs from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import { createHash } from 'node:crypto';
import {
  Session,
  SessionId,
  SessionLogOffset,
  SESSION_FORMAT_VERSION,
} from '@deepseek-ai/dsh-session';

export const inject = ['sessionPersistence', 'workspaceRegistry'];

const BRIDGE_VERSION = '0.1.0';
const PROTOCOL_VERSION = 1;
const POLL_MS = 500;
const HEARTBEAT_MS = 2000;
const JOB_SUFFIX = '.job.json';
const RESULT_SUFFIX = '.result.json';
const IMPORT_DESCRIPTOR_SUFFIX = '/dsh-sessionrelay/import.jsonl';
const SAFE_FILE_ID = /^[A-Za-z0-9._-]{1,120}$/;

/**
 * Apply the SessionRelay bridge.
 *
 * The bridge watches an inbox below DSH_HOME and processes one import job at a
 * time. It restores each Session with the DSH Session API and the configured
 * JSONL persistence backend, never by assembling or rewriting event logs.
 *
 * @param {import('@deepseek-ai/cordis').Context} ctx
 */
export function apply(ctx) {
  const dshHome = process.env.DSH_HOME || path.join(os.homedir(), '.dsh');
  const bridgeRoot = path.join(dshHome, 'sessionrelay-bridge');
  const inboxDir = path.join(bridgeRoot, 'inbox');
  const outboxDir = path.join(bridgeRoot, 'outbox');
  const processingDir = path.join(bridgeRoot, 'processing');
  const heartbeatPath = path.join(bridgeRoot, 'heartbeat.json');
  const startedAt = new Date().toISOString();

  /** @type {Promise<void> | undefined} */
  let active = undefined;
  let activeJobId = null;
  let stopped = false;
  let timer = null;
  let heartbeatTimer = null;
  let startup = null;

  const logger = ctx.logger;
  const info = (message) => {
    try {
      logger?.info?.(`sessionrelay-dsh-bridge: ${message}`);
    } catch {
      // Logging must never break import.
    }
  };
  const warn = (message) => {
    try {
      logger?.warn?.(`sessionrelay-dsh-bridge: ${message}`);
    } catch {
      // Logging must never break import.
    }
  };

  async function writeHeartbeat() {
    const value = {
      protocolVersion: PROTOCOL_VERSION,
      bridgeVersion: BRIDGE_VERSION,
      dshHome,
      pid: process.pid,
      startedAt,
      updatedAt: new Date().toISOString(),
      activeJobId,
    };
    await fs.writeFile(heartbeatPath, JSON.stringify(value, null, 2) + '\n', 'utf8');
  }

  async function ensureDirectories() {
    await fs.mkdir(inboxDir, { recursive: true });
    await fs.mkdir(outboxDir, { recursive: true });
    await fs.mkdir(processingDir, { recursive: true });
  }

  async function recoverProcessingJobs() {
    const entries = await fs.readdir(processingDir, { withFileTypes: true }).catch(() => []);
    for (const entry of entries) {
      if (!entry.isFile() || !entry.name.endsWith(JOB_SUFFIX)) continue;
      const source = path.join(processingDir, entry.name);
      const destination = path.join(inboxDir, entry.name);
      try {
        await fs.access(destination);
        await fs.unlink(source);
      } catch {
        await fs.rename(source, destination).catch((error) => warn(`could not recover ${entry.name}: ${String(error)}`));
      }
    }
  }

  function safeFileId(name) {
    if (!SAFE_FILE_ID.test(name)) {
      throw new Error(`invalid bridge job id: ${name}`);
    }
    return name;
  }

  function jobResultPath(jobId) {
    return path.join(outboxDir, `${jobId}${RESULT_SUFFIX}`);
  }

  async function writeJsonAtomic(file, value) {
    const temporary = `${file}.tmp-${process.pid}-${Date.now()}`;
    await fs.writeFile(temporary, JSON.stringify(value, null, 2) + '\n', 'utf8');
    try {
      await fs.rename(temporary, file);
    } catch (error) {
      await fs.unlink(temporary).catch(() => {});
      if (error && (error.code === 'EEXIST' || error.code === 'EPERM' || error.code === 'EACCES')) {
        await fs.unlink(file).catch(() => {});
        await fs.rename(temporary, file);
        return;
      }
      throw error;
    }
  }

  async function processNext() {
    if (stopped || active) return;
    const names = (await fs.readdir(inboxDir)).filter((name) => name.endsWith(JOB_SUFFIX)).sort();
    if (names.length === 0) return;
    const name = names[0];
    const jobId = name.slice(0, -JOB_SUFFIX.length);
    if (!SAFE_FILE_ID.test(jobId)) {
      warn(`ignoring job with unsafe id: ${name}`);
      await fs.unlink(path.join(inboxDir, name)).catch(() => {});
      return;
    }
    const source = path.join(inboxDir, name);
    const processing = path.join(processingDir, name);
    try {
      await fs.rename(source, processing);
    } catch (error) {
      if (error?.code === 'ENOENT') return;
      throw error;
    }

    activeJobId = jobId;
    let result;
    try {
      const text = await fs.readFile(processing, 'utf8');
      const job = JSON.parse(text);
      result = await handleJob(ctx, job, { dshHome, jobId });
    } catch (error) {
      result = {
        protocolVersion: PROTOCOL_VERSION,
        bridgeVersion: BRIDGE_VERSION,
        jobId,
        mode: 'apply',
        status: 'failed',
        ready: false,
        conflicts: [],
        errors: [String(error?.message || error)],
        warnings: [],
        imported: [],
        startedAt: new Date().toISOString(),
        finishedAt: new Date().toISOString(),
      };
    }
    try {
      safeFileId(jobId);
      await writeJsonAtomic(jobResultPath(jobId), result);
    } catch (error) {
      warn(`could not write result for ${jobId}: ${String(error)}`);
      throw error;
    }
    await fs.unlink(processing).catch(() => {});
    activeJobId = null;
  }

  async function tick() {
    if (stopped || active) return;
    active = (async () => {
      try {
        await processNext();
      } catch (error) {
        warn(`job processing failed: ${String(error)}`);
      }
    })();
    try {
      await active;
    } finally {
      active = undefined;
      activeJobId = null;
    }
  }

  async function start() {
    await ensureDirectories();
    await recoverProcessingJobs();
    await writeHeartbeat();
    if (stopped) return;
    timer = setInterval(() => void tick(), POLL_MS);
    heartbeatTimer = setInterval(() => {
      writeHeartbeat().catch((error) => warn(`heartbeat failed: ${String(error)}`));
    }, HEARTBEAT_MS);
    info(`bridge ready at ${bridgeRoot}`);
    await tick();
  }

  ctx.effect(() => {
    stopped = false;
    startup = start().catch((error) => {
      warn(`startup failed: ${String(error)}`);
    });
    return async () => {
      stopped = true;
      if (timer) clearInterval(timer);
      if (heartbeatTimer) clearInterval(heartbeatTimer);
      await startup;
      await active;
      await fs.unlink(heartbeatPath).catch(() => {});
    };
  }, 'sessionrelay-dsh-bridge: inbox poller');
}

function sha256(bytes) {
  return createHash('sha256').update(bytes).digest('hex');
}

function parseJsonLines(text, label) {
  const lines = text.split('\n').map((line) => line.trim()).filter(Boolean);
  if (lines.length === 0) {
    throw new Error(`${label}: empty JSONL file`);
  }
  return lines.map((line, index) => {
    try {
      return JSON.parse(line);
    } catch (error) {
      throw new Error(`${label}: line ${index + 1} is not valid JSON: ${String(error)}`);
    }
  });
}

function safePackPath(packDir, relative, label) {
  if (typeof relative !== 'string' || relative.length === 0) {
    throw new Error(`${label}: missing relative path`);
  }
  if (relative.includes('\\') || path.isAbsolute(relative)) {
    throw new Error(`${label}: unsafe relative path ${relative}`);
  }
  const resolved = path.resolve(packDir, ...relative.split('/'));
  const root = packDir.endsWith(path.sep) ? packDir : `${packDir}${path.sep}`;
  if (resolved !== packDir && !resolved.startsWith(root)) {
    throw new Error(`${label}: path escapes the pack directory: ${relative}`);
  }
  return resolved;
}

function manifestFileMap(manifest) {
  const files = new Map();
  for (const entry of Array.isArray(manifest.files) ? manifest.files : []) {
    if (entry && typeof entry.path === 'string') {
      files.set(entry.path, entry);
    }
  }
  return files;
}

function findImportNative(session) {
  const nativeFiles = Array.isArray(session.native_files) ? session.native_files : [];
  const file = nativeFiles.find(
    (entry) => typeof entry?.path === 'string' && entry.path.endsWith(IMPORT_DESCRIPTOR_SUFFIX),
  );
  if (!file) {
    throw new Error(`session ${session.session_id}: missing DSH import descriptor`);
  }
  return file;
}

function attachmentHashFromNativePath(relative) {
  if (typeof relative !== 'string') return undefined;
  const normalized = relative.replaceAll('\\', '/');
  const match = /(?:^|\/)attachments\/v1\/objects\/([0-9a-f]{2})\/([0-9a-f]{64})$/i.exec(normalized);
  if (!match) return undefined;
  return match[2].toLowerCase();
}

function collectImageAndFileReferences(events) {
  const images = new Map();
  const unsupportedFiles = new Map();
  const stack = [...events];
  while (stack.length > 0) {
    const value = stack.pop();
    if (value === null || typeof value !== 'object') continue;
    if (Array.isArray(value)) {
      for (const item of value) stack.push(item);
      continue;
    }
    const type = value.type;
    const attachment = value.attachment;
    if (type === 'image' && attachment && typeof attachment.attachmentId === 'string') {
      const id = attachment.attachmentId;
      const previous = images.get(id);
      const mediaType = typeof attachment.mediaType === 'string' ? attachment.mediaType : undefined;
      const name = typeof attachment.name === 'string' ? attachment.name : undefined;
      if (previous && previous.mediaType !== mediaType) {
        throw new Error(`image ${id} is referenced with conflicting media types`);
      }
      if (!mediaType) {
        throw new Error(`image ${id} has no media type`);
      }
      images.set(id, { mediaType, name: previous?.name ?? name });
    } else if (type === 'file' && attachment && typeof attachment.attachmentId === 'string') {
      const id = attachment.attachmentId;
      if (!unsupportedFiles.has(id)) unsupportedFiles.set(id, { id, name: attachment.name });
    }
    for (const child of Object.values(value)) {
      if (child !== null && typeof child === 'object') stack.push(child);
    }
  }
  return { images, unsupportedFiles };
}

function targetHeaderFor(header, targetCanonical) {
  if (!header || typeof header !== 'object') {
    throw new Error('session import descriptor has no header');
  }
  if (header.type !== 'session' || header.version !== SESSION_FORMAT_VERSION) {
    throw new Error(
      `unsupported source DSH session header: type=${String(header.type)} version=${String(header.version)}`,
    );
  }
  if (typeof header.id !== 'string' || header.id.length === 0) {
    throw new Error('session import descriptor has no session id');
  }
  if (header.isSeeded === true) {
    throw new Error(
      `session ${header.id} is a seeded/forked session; seeded DSH import is not supported by this bridge version`,
    );
  }
  if (typeof header.createdAt !== 'number' || !Number.isFinite(header.createdAt)) {
    throw new Error(`session ${header.id}: invalid createdAt`);
  }
  const result = {
    version: SESSION_FORMAT_VERSION,
    id: SessionId(header.id),
    createdAt: header.createdAt,
    cwd: targetCanonical,
    isSeeded: false,
  };
  if (typeof header.parentSession === 'string' && header.parentSession.length > 0) {
    result.parentSession = SessionId(header.parentSession);
  }
  if (typeof header.origin === 'string' && header.origin.length > 0) {
    result.origin = header.origin;
  }
  if (Number.isInteger(header.delegationDepth)) {
    result.delegationDepth = header.delegationDepth;
  }
  if (typeof header.agentPreset === 'string' && header.agentPreset.length > 0) {
    result.agentPreset = header.agentPreset;
  }
  return result;
}

function validateTargetPath(value) {
  if (typeof value !== 'string' || value.length === 0) {
    throw new Error('targetProject must be a non-empty path');
  }
  return value;
}

/**
 * Plan or apply one extracted project pack.
 *
 * @param {import('@deepseek-ai/cordis').Context} ctx
 * @param {unknown} rawJob
 * @param {{ dshHome: string, jobId: string }} runtime
 */
async function handleJob(ctx, rawJob, runtime) {
  const startedAt = new Date().toISOString();
  const job = rawJob && typeof rawJob === 'object' ? rawJob : {};
  const mode = job.mode === 'apply' ? 'apply' : 'plan';
  const jobId = runtime.jobId;
  const errors = [];
  const warnings = [];
  const conflicts = [];
  /** @type {Array<{id: string, title: string}>} */
  let sessionList = [];
  /** @type {Array<Record<string, unknown>>} */
  let preparedSessions = [];
  const preparedImages = new Map();
  let manifest = null;
  let targetProject = null;
  let targetCanonical = null;
  let existingWorkspace = null;
  let packDir = null;
  let workspaceTitle = typeof job.workspaceTitle === 'string' && job.workspaceTitle.length > 0 ? job.workspaceTitle : undefined;

  const finish = (status, extra = {}) => ({
    protocolVersion: PROTOCOL_VERSION,
    bridgeVersion: BRIDGE_VERSION,
    jobId,
    mode,
    status,
    ready: status === 'planned' || status === 'applied',
    sourceProject: manifest?.project?.path ?? null,
    targetProject,
    targetProjectCanonical: targetCanonical,
    workspace: existingWorkspace
      ? {
          id: String(existingWorkspace.id),
          title: existingWorkspace.title,
          path: existingWorkspace.path,
          existing: true,
        }
      : null,
    sessions: sessionList,
    images: preparedImages.size,
    imagesSaved: 0,
    conflicts,
    errors,
    warnings,
    imported: [],
    importedSessionIds: [],
    startedAt,
    finishedAt: new Date().toISOString(),
    ...extra,
  });

  try {
    if (job.version !== PROTOCOL_VERSION) {
      throw new Error(`unsupported bridge job version: ${String(job.version)}`);
    }
    if (job.id !== undefined && job.id !== jobId) {
      throw new Error(`job id ${String(job.id)} does not match its file name ${jobId}`);
    }
    if (typeof job.packDir !== 'string' || job.packDir.length === 0) {
      throw new Error('packDir must be a non-empty path');
    }
    if (mode === 'apply' && job.apply !== true) {
      // SessionRelay uses an explicit apply flag. This prevents an accidental
      // write when a plan request is replayed after a crash.
      throw new Error('apply jobs must set apply=true');
    }
    targetProject = validateTargetPath(job.targetProject);
    packDir = await fs.realpath(job.packDir);
    targetCanonical = await fs.realpath(targetProject);
    const targetStat = await fs.stat(targetCanonical);
    if (!targetStat.isDirectory()) {
      throw new Error(`target project is not a directory: ${targetProject}`);
    }

    const manifestText = await fs.readFile(path.join(packDir, 'manifest.json'), 'utf8');
    manifest = JSON.parse(manifestText);
    if (manifest.format !== 'sessionrelay.archive/1') {
      throw new Error(`unsupported project pack format: ${String(manifest.format)}`);
    }
    if (manifest.project?.agent !== 'deepseek-harness') {
      throw new Error(`project pack agent ${String(manifest.project?.agent)} is not deepseek-harness`);
    }
    if (!Array.isArray(manifest.sessions) || manifest.sessions.length === 0) {
      throw new Error('project pack contains no sessions');
    }
    const fileEntries = manifestFileMap(manifest);
    const attachmentCandidates = new Map();

    for (const session of manifest.sessions) {
      if (!session || typeof session !== 'object') {
        throw new Error('project pack contains an invalid session entry');
      }
      const sessionId = session.session_id;
      if (typeof sessionId !== 'string' || sessionId.length === 0) {
        throw new Error('project pack session has no session_id');
      }
      const importNative = findImportNative(session);
      const importPath = safePackPath(packDir, importNative.path, `session ${sessionId} import descriptor`);
      const importBytes = await fs.readFile(importPath);
      const importManifest = fileEntries.get(importNative.path);
      if (importManifest && (importManifest.size_bytes !== importBytes.length || importManifest.sha256 !== sha256(importBytes))) {
        throw new Error(`session ${sessionId}: import descriptor failed manifest verification`);
      }
      const lines = parseJsonLines(importBytes.toString('utf8'), `session ${sessionId}`);
      const header = lines[0];
      const events = rawEvents(lines, sessionId);
      if (header?.type !== 'session' || header.id !== sessionId) {
        throw new Error(`session ${sessionId}: import descriptor header id does not match the manifest`);
      }
      const targetHeader = targetHeaderFor(header, targetCanonical);
      // Construction validates the current event vocabulary and surface rules
      // before any target persistence is touched.
      const sessionInstance = Session.create(SessionId(sessionId), events, targetHeader);
      const inheritedEventCount = sessionInstance.inheritedEventCount;
      const references = collectImageAndFileReferences(events);
      if (references.unsupportedFiles.size > 0) {
        errors.push(`session ${sessionId}: ${references.unsupportedFiles.size} file attachment(s) are not supported by this bridge version`);
      }
      preparedSessions.push({
        id: sessionId,
        title: typeof session.title === 'string' && session.title.length > 0
          ? session.title
          : deriveTitle(events, sessionId),
        events,
        targetHeader,
        targetSessionId: SessionId(sessionId),
        inheritedEventCount,
        importPath,
      });
      sessionList.push({
        id: sessionId,
        title: typeof session.title === 'string' && session.title.length > 0
          ? session.title
          : deriveTitle(events, sessionId),
        eventCount: events.length,
        imageCount: references.images.size,
      });
      for (const native of Array.isArray(session.native_files) ? session.native_files : []) {
        if (native?.role !== 'attachment') continue;
        const hash = attachmentHashFromNativePath(native.path);
        if (!hash) continue;
        const candidateId = `sha256:${hash}`;
        if (!attachmentCandidates.has(candidateId)) {
          attachmentCandidates.set(candidateId, {
            id: candidateId,
            nativePath: native.path,
            hash,
          });
        }
      }
      for (const [id, image] of references.images) {
        const previous = preparedImages.get(id);
        if (previous && previous.mediaType !== image.mediaType) {
          throw new Error(`image ${id} is referenced with conflicting media types`);
        }
        preparedImages.set(id, { ...image });
      }
    }

    if (new Set(preparedSessions.map((session) => session.id)).size !== preparedSessions.length) {
      errors.push('project pack contains duplicate session ids');
    }
    for (const [id, image] of preparedImages) {
      const candidate = attachmentCandidates.get(id);
      if (!candidate) {
        errors.push(`image ${id}: no native attachment file is present in the project pack`);
        continue;
      }
      const imageFile = safePackPath(packDir, candidate.nativePath, `attachment ${id}`);
      const bytes = await fs.readFile(imageFile);
      const digest = sha256(bytes);
      if (digest !== candidate.hash) {
        errors.push(`image ${id}: attachment bytes do not match their content hash`);
        continue;
      }
      const manifestEntry = fileEntries.get(candidate.nativePath);
      if (manifestEntry && (manifestEntry.sha256 !== digest || manifestEntry.size_bytes !== bytes.length)) {
        errors.push(`image ${id}: attachment failed manifest verification`);
        continue;
      }
      image.nativePath = candidate.nativePath;
      image.packPath = imageFile;
      image.digest = digest;
    }

    const existingSnapshots = await ctx.sessionPersistence.list();
    const existingIds = new Set(existingSnapshots.map((snapshot) => snapshot.header.id));
    for (const session of preparedSessions) {
      if (existingIds.has(session.id)) conflicts.push(session.id);
    }

    existingWorkspace = ctx.workspaceRegistry
      .list()
      .find((workspace) => samePath(workspace.path, targetCanonical)) ?? null;

    if (errors.length > 0 || conflicts.length > 0) {
      if (mode === 'plan') {
        return finish('blocked');
      }
      return finish('failed');
    }

    if (preparedImages.size > 0 && ctx.get('attachments') === undefined) {
      errors.push('the target DSH composition does not mount an attachment service; image attachments cannot be imported');
      return finish(mode === 'plan' ? 'blocked' : 'failed');
    }

    if (mode === 'plan') {
      return finish('planned');
    }

    // Apply writes only new Session ids. Conflicts were refused above.
    const attachments = ctx.get('attachments');
    let workspace = existingWorkspace;
    try {
      if (!workspace) {
        workspace = await ctx.workspaceRegistry.create(targetCanonical, workspaceTitle);
      }
      if (!samePath(workspace.path, targetCanonical)) {
        throw new Error(`the target workspace resolved to ${workspace.path}, expected ${targetCanonical}`);
      }
    } catch (error) {
      throw new Error(`could not create or resolve the target workspace: ${String(error)}`);
    }

    let imagesSaved = 0;
    for (const [id, image] of preparedImages) {
      if (!image.packPath) {
        throw new Error(`image ${id}: no verified attachment bytes are available`);
      }
      const bytes = await fs.readFile(image.packPath);
      if (sha256(bytes) !== image.digest) {
        throw new Error(`image ${id}: attachment bytes changed after preflight`);
      }
      let saved;
      try {
        saved = await attachments.saveImage({
          data: new Uint8Array(bytes),
          mediaType: image.mediaType,
          ...(image.name ? { name: image.name } : {}),
        });
      } catch (error) {
        throw new Error(`image ${id}: target attachment admission failed: ${String(error)}`);
      }
      if (saved.attachmentId !== id) {
        throw new Error(`image ${id}: target attachment id changed to ${saved.attachmentId}; refusing to import mismatched references`);
      }
      imagesSaved += 1;
    }

    const cache = ctx.get('sessionProjectionCache');
    const imported = [];
    /** @type {string[]} */
    const importedIds = [];
    for (const session of preparedSessions) {
      let written = false;
      try {
        const handle = await ctx.sessionPersistence.create(session.targetHeader, {
          inheritedEventCount: session.inheritedEventCount,
        });
        try {
          await handle.append(session.events);
          await handle.flush();
        } finally {
          await handle.close();
        }
        written = true;
        if (cache) {
          cache.coldSnapshot(session.targetHeader, session.inheritedEventCount, session.events);
        }
        await workspace.attachSession(session.targetSessionId);
        imported.push({ id: session.id, title: session.title });
        importedIds.push(session.id);
      } catch (error) {
        errors.push(`session ${session.id}: ${String(error)}`);
        if (!written) {
          break;
        }
        break;
      }
    }
    const status = imported.length === preparedSessions.length
      ? 'applied'
      : imported.length > 0
        ? 'partial'
        : 'failed';
    return finish(status, {
      workspace: {
        id: String(workspace.id),
        title: workspace.title,
        path: workspace.path,
        existing: existingWorkspace !== null,
      },
      imagesSaved,
      imported,
      importedSessionIds: importedIds,
    });
  } catch (error) {
    errors.push(String(error?.message || error));
    return finish(mode === 'plan' ? 'blocked' : 'failed');
  }
}

function rawEvents(lines, sessionId) {
  const events = lines.slice(1);
  if (events.length === 0) {
    throw new Error(`session ${sessionId}: import descriptor contains no events`);
  }
  return events;
}

function deriveTitle(events, fallback) {
  for (let index = events.length - 1; index >= 0; index -= 1) {
    const event = events[index];
    if (event?.type === 'session/title' && typeof event.data?.title === 'string' && event.data.title.trim()) {
      return event.data.title.trim();
    }
  }
  return fallback;
}

function samePath(left, right) {
  if (process.platform === 'win32') {
    return left.toLowerCase() === right.toLowerCase();
  }
  return left === right;
}
