// IndexedDB & in-memory recent history cache for Naro web client.
export function createHistoryStore({
  deviceScope,
  activeTargetProvider,
  finishedRuns,
  retainEarlierRun,
}) {
  const recentHistory = new Map();
  const historyMemoryLimit = 8;
  const historyDiskLimit = 24;
  const historyMemoryEntryBytes = 2 * 1024 * 1024;
  const historyDiskEntryBytes = 24 * 1024 * 1024;
  const historyDiskBytes = 96 * 1024 * 1024;
  let historyDatabase;

  function openHistoryDatabase() {
    historyDatabase ??= new Promise(resolve => {
      const request = indexedDB.open("narolink-conversation-history", 2);
      request.onupgradeneeded = event => {
        if (event.oldVersion < 1) {
          request.result.createObjectStore("transcripts");
          request.result.createObjectStore("entries");
        }
        request.result.createObjectStore("deviceViews").createIndex("saved", "saved");
      };
      request.onsuccess = () => {
        const database = request.result;
        database.onversionchange = () => database.close();
        resolve(database);
      };
      request.onerror = request.onblocked = () => resolve(null);
    }).catch(() => null);
    return historyDatabase;
  }

  async function withHistoryStore(action) {
    try {
      const database = await openHistoryDatabase();
      if (!database) return;
      return await new Promise((resolve, reject) => {
        const transaction = database.transaction(["transcripts", "entries"], "readwrite");
        const request = action(transaction.objectStore("transcripts"), transaction.objectStore("entries"));
        transaction.oncomplete = () => resolve(request?.result);
        transaction.onabort = () => reject(transaction.error);
      });
    } catch {
      // History remains available from the computer when browser storage is unavailable.
    }
  }

  // A tab owns its device drafts. Use structured clones so attachment bytes survive a page change.
  async function deviceViewRecord(tab, account, state) {
    const db = await openHistoryDatabase();
    if (!db) throw new Error("Device workspace storage unavailable");
    const key = [tab, account, deviceScope];
    return new Promise((resolve, reject) => {
      const tx = db.transaction("deviceViews", "readwrite");
      const store = tx.objectStore("deviceViews");
      let result;
      if (state) {
        store.put({saved: Date.now(), state}, key);
        const expired = store.index("saved").openKeyCursor(IDBKeyRange.upperBound(Date.now() - 30 * 86400000));
        expired.onsuccess = () => {
          if (!expired.result) return;
          store.delete(expired.result.primaryKey);
          expired.result.continue();
        };
      } else {
        const request = store.get(key);
        request.onsuccess = () => { result = request.result?.state; };
        store.delete(key);
      }
      tx.oncomplete = () => resolve(result);
      tx.onabort = () => reject(tx.error);
    });
  }

  async function forgetDeviceViews(tab) {
    const db = tab && await openHistoryDatabase();
    if (db) db.transaction("deviceViews", "readwrite").objectStore("deviceViews")
      .delete(IDBKeyRange.bound([tab], [tab, []]));
  }

  function historyKey(target) {
    return [deviceScope, target.provider, target.sessionId];
  }

  function recentHistoryKey(target) {
    return JSON.stringify(target.sessionId ? historyKey(target) : [deviceScope, target.provider, "run", target.run]);
  }

  function updateRecentHistory(key, update) {
    const entry = {...recentHistory.get(key), ...update};
    recentHistory.delete(key);
    if (entry.transcript || entry.live) recentHistory.set(key, entry);
    if (recentHistory.size > historyMemoryLimit) recentHistory.delete(recentHistory.keys().next().value);
  }

  function rememberRecentHistory(target, transcript) {
    updateRecentHistory(recentHistoryKey(target), {transcript});
  }

  function rememberVisibleRun(target) {
    if (!target.sessionId && !target.run) return;
    const {snapshot, earlierRuns, turnClockStartedAt} = target;
    const live = (snapshot || earlierRuns.length) && new Blob([JSON.stringify([snapshot, earlierRuns])]).size <= historyMemoryEntryBytes
      ? {snapshot, earlierRuns, turnClockStartedAt, engine: activeTargetProvider(target), model: target.model, effort: target.effort, fast: target.fast, fastModel: target.fastModel}
      : null;
    updateRecentHistory(recentHistoryKey(target), {live});
  }

  function restoreHistory(target, transcript) {
    const revision = transcript.revision ?? null;
    if (target.historyRevision !== revision || target.messages.length !== transcript.messages.length) {
      target.finishedTurnElapsed = null;
    }
    target.messages = transcript.messages;
    if (Array.isArray(transcript.agents)) target.historyAgents = transcript.agents;
    target.historyRevision = revision;
    target.historyModel = transcript.model ?? null;
    target.historyEffort = transcript.reasoning_effort ?? null;
    target.historyWarning = target.warning = transcript.warning ?? "";
    target.historyLoaded = true;
  }

  function saveHistory(target, transcript) {
    const key = historyKey(target);
    const payload = JSON.stringify(transcript);
    const bytes = payload.length > historyDiskEntryBytes ? Infinity : new Blob([payload]).size;
    rememberRecentHistory(target, bytes <= historyMemoryEntryBytes ? transcript : null);
    if (bytes > historyDiskEntryBytes) {
      forgetHistory(target);
      return;
    }
    void withHistoryStore((records, entries) => {
      const stored = records.get(key);
      stored.onsuccess = () => {
        if (stored.result?.payload === payload) return;
        records.put({payload, bytes}, key);
        entries.put({key, bytes, touched: Date.now()}, key);
        const all = entries.getAll();
        all.onsuccess = () => {
          const ordered = all.result.sort((a, b) => b.touched - a.touched);
          let total = 0;
          for (const [index, entry] of ordered.entries()) {
            total += entry.bytes;
            if (index >= historyDiskLimit || total > historyDiskBytes) {
              records.delete(entry.key);
              entries.delete(entry.key);
            }
          }
        };
      };
    });
  }

  function touchHistoryEntry(entries, key) {
    const request = entries.get(key);
    request.onsuccess = () => {
      if (request.result) entries.put({...request.result, touched: Date.now()}, key);
    };
  }

  async function readHistory(target) {
    const key = historyKey(target);
    const record = await withHistoryStore((records, entries) => {
      touchHistoryEntry(entries, key);
      return records.get(key);
    });
    if (record) {
      try {
        const transcript = JSON.parse(record.payload);
        if (Array.isArray(transcript?.messages)) return {transcript, bytes:record.bytes};
      } catch {}
    }
  }

  function restoreRecentHistory(target) {
    const key = recentHistoryKey(target);
    const cached = recentHistory.get(key);
    if (!cached) return;
    updateRecentHistory(key);
    if (cached.transcript) restoreHistory(target, cached.transcript);
    const live = cached.live;
    if (!live) return;
    target.earlierRuns = live.earlierRuns.slice();
    if (!live.snapshot) return;
    if (live.snapshot.status === "running" && finishedRuns.has(live.snapshot.id)) return;
    if (target.run && target.run !== live.snapshot.id) {
      retainEarlierRun(target, live.snapshot);
      return;
    }
    target.snapshot = live.snapshot;
    target.runModel = live.snapshot.model ?? target.runModel;
    target.runProvider = live.snapshot.active_provider ?? target.runProvider;
    target.turnClockStartedAt = live.turnClockStartedAt;
    if (!target.sessionId && activeTargetProvider(target) === live.engine) {
      if (live.effort && live.model) {
        target.model = live.model;
        target.effort = live.effort;
      }
      target.fast = live.fast;
      target.fastModel = live.fastModel;
    }
    if (live.snapshot.status === "running") {
      target.run = live.snapshot.id;
      target.busy = true;
    } else {
      target.run = null;
      target.busy = false;
      target.lastFinished = live.snapshot.id;
    }
  }

  function forgetHistory(target = null) {
    if (target) {
      const key = historyKey(target);
      recentHistory.delete(JSON.stringify(key));
    } else {
      recentHistory.clear();
    }
    void withHistoryStore((records, entries) => {
      const selector = target ? historyKey(target) : IDBKeyRange.bound([deviceScope], [deviceScope, []]);
      records.delete(selector);
      entries.delete(selector);
    });
  }


  return {
    deviceViewRecord,
    forgetDeviceViews,
    recentHistory,
    historyMemoryEntryBytes,
    openHistoryDatabase,
    withHistoryStore,
    historyKey,
    recentHistoryKey,
    updateRecentHistory,
    rememberRecentHistory,
    rememberVisibleRun,
    restoreHistory,
    saveHistory,
    touchHistoryEntry,
    readHistory,
    restoreRecentHistory,
    forgetHistory,
  };
}
