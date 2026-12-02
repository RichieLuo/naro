// Web Crypto keypair management, client IDs & v2 invite parsing.
export function createCryptoHelpers({
  clientIdsKey,
  devicePrefix,
  deviceScope,
  connectionAddress,
}) {
  let webCryptoDb = null;

  function isLoopbackOrigin() {
    return location.protocol === "http:" && ["127.0.0.1", "[::1]", "localhost"].includes(location.hostname);
  }

  function savedClientIds() {
    try {
      return new Map(Object.entries(JSON.parse(localStorage.getItem(clientIdsKey) || "{}")));
    } catch {
      return new Map();
    }
  }

  function rememberClientId(scope, clientId) {
    const map = savedClientIds();
    if (!clientId) map.delete(scope);
    else map.set(scope, clientId);
    localStorage.setItem(clientIdsKey, JSON.stringify(Object.fromEntries(map)));
  }

  function toBase64Url(bytes) {
    let binary = "";
    for (let i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]);
    return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  }

  function openCryptoDb() {
    webCryptoDb ??= new Promise(resolve => {
      const req = indexedDB.open("naro-client-crypto-v2", 1);
      req.onupgradeneeded = () => { req.result.createObjectStore("keys"); };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => resolve(null);
    }).catch(() => null);
    return webCryptoDb;
  }

  async function getOrCreateWebKeypair() {
    if (!crypto?.subtle) throw new Error("当前浏览器环境不支持 Web Crypto 安全密钥（需要 HTTPS）。");
    const db = await openCryptoDb();
    if (db) {
      const existing = await new Promise(resolve => {
        const tx = db.transaction("keys", "readonly");
        const req = tx.objectStore("keys").get("p256");
        req.onsuccess = () => resolve(req.result || null);
        req.onerror = () => resolve(null);
      });
      if (existing?.privateKey && existing?.publicKeyRaw instanceof Uint8Array) {
        return existing;
      }
    }
    const pair = await crypto.subtle.generateKey(
      {name: "ECDSA", namedCurve: "P-256"},
      false,
      ["sign", "verify"]
    );
    const rawPub = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
    const record = {privateKey: pair.privateKey, publicKeyRaw: rawPub, publicKeyB64: toBase64Url(rawPub)};
    if (db) {
      await new Promise(resolve => {
        const tx = db.transaction("keys", "readwrite");
        tx.objectStore("keys").put(record, "p256");
        tx.oncomplete = tx.onerror = tx.onabort = () => resolve();
      });
    }
    return record;
  }

  async function signWebMessage(messageBytes) {
    const {privateKey} = await getOrCreateWebKeypair();
    const sig = await crypto.subtle.sign({name: "ECDSA", hash: "SHA-256"}, privateKey, messageBytes);
    return toBase64Url(new Uint8Array(sig));
  }

  function concatBytes(...parts) {
    const total = parts.reduce((acc, p) => acc + p.length, 0);
    const out = new Uint8Array(total);
    let offset = 0;
    for (const p of parts) {
      out.set(p, offset);
      offset += p.length;
    }
    return out;
  }

  function parseV2Invite(raw) {
    const text = (raw || "").trim();
    const fromToken = (scopePath, token) => {
      const parts = token.split(".");
      if (parts.length !== 3 || parts[0] !== "v2" || !/^[\da-f]{32}$/.test(parts[1]) || parts[2].length < 32) {
        return null;
      }
      return {scope: scopePath, invite_id: parts[1], invite_secret: parts[2]};
    };
    if (text.startsWith("v2.")) {
      return devicePrefix ? fromToken(deviceScope, text) : null;
    }
    const url = connectionAddress(text);
    if (!url || !url.hash.startsWith("#invite=")) return null;
    if (url.origin !== location.origin) return null;
    const parsed = fromToken(url.pathname, url.hash.slice(8));
    return parsed ? {...parsed, url} : null;
  }

  function browserClientName() {
    const ua = navigator.userAgent || "";
    if (/iPhone/i.test(ua)) return "iPhone 浏览器";
    if (/iPad/i.test(ua)) return "iPad 浏览器";
    if (/Android/i.test(ua)) return "Android 浏览器";
    if (/Macintosh/i.test(ua)) return "Mac 浏览器";
    if (/Windows/i.test(ua)) return "Windows 浏览器";
    return "网页浏览器";
  }

  return {
    isLoopbackOrigin,
    savedClientIds,
    rememberClientId,
    toBase64Url,
    getOrCreateWebKeypair,
    signWebMessage,
    concatBytes,
    parseV2Invite,
    browserClientName,
  };
}
