// Camera QR code scanner for pairing devices in Naro web client.
export function createScanner({
  scanDialog,
  scanVideo,
  scanStatus,
  deviceDialog,
  notice,
  connectionAddress,
  parseV2Invite,
  startRemoteInvitePairing,
  navigateDevice,
  getPaired,
}) {
  let scanSession = null;

  function stopScanner() {
    const session = scanSession;
    if (!session) return;
    scanSession = null;
    clearTimeout(session.timer);
    session.worker?.terminate();
    scanVideo.srcObject?.getTracks().forEach(track => track.stop());
    scanVideo.srcObject = null;
  }

  function closeScanner() {
    stopScanner();
    scanDialog.close();
  }

  async function startScanner() {
    if (scanDialog.open) return;
    scanDialog.showModal();
    if (!navigator.mediaDevices?.getUserMedia) {
      notice(scanStatus, "此浏览器无法使用相机。可以使用手机系统相机扫码，或手动连接。");
      return;
    }

    const session = {worker: null, timer: null};
    scanSession = session;
    const fail = message => {
      if (scanSession !== session) return;
      stopScanner();
      notice(scanStatus, message);
    };
    notice(scanStatus, "正在打开相机…");
    try {
      const stream = await navigator.mediaDevices.getUserMedia({video: {facingMode: {ideal: "environment"}}, audio: false});
      if (scanSession !== session) {
        stream.getTracks().forEach(track => track.stop());
        return;
      }
      scanVideo.srcObject = stream;
      await scanVideo.play();
      if (scanSession !== session) return;
      for (const track of stream.getVideoTracks()) {
        track.addEventListener("ended", () => fail("相机已关闭，请关闭扫码窗口后重试。"));
      }

      const canvas = document.createElement("canvas");
      const context = canvas.getContext("2d", {willReadFrequently: true});
      if (!context) throw new Error("Camera frames are unavailable");
      const worker = new Worker("/qr-worker.js");
      session.worker = worker;
      const nextFrame = () => { session.timer = setTimeout(readFrame, 120); };
      function readFrame() {
        if (scanSession !== session) return;
        const {videoWidth, videoHeight, readyState} = scanVideo;
        if (readyState < 2 || !videoWidth || !videoHeight) return nextFrame();
        const scale = Math.min(1, 720 / Math.max(videoWidth, videoHeight));
        const width = Math.max(1, Math.round(videoWidth * scale));
        const height = Math.max(1, Math.round(videoHeight * scale));
        if (canvas.width !== width || canvas.height !== height) {
          canvas.width = width;
          canvas.height = height;
        }
        context.drawImage(scanVideo, 0, 0, width, height);
        const {data} = context.getImageData(0, 0, width, height);
        worker.postMessage({width, height, data}, [data.buffer]);
      }
      worker.addEventListener("message", ({data}) => {
        if (scanSession !== session) return;
        if (data) {
          const url = connectionAddress(data);
          if (url && (/^#pair=\d{8}$/.test(url.hash) || /^#invite=v2\.[\da-f]{32}\.[A-Za-z0-9_-]{32,}$/.test(url.hash))) {
            closeScanner();
            if (deviceDialog.open) deviceDialog.close();
            if (url.hash.startsWith("#invite=")) {
              if (url.origin === location.origin && url.pathname === location.pathname) {
                void startRemoteInvitePairing(parseV2Invite(url.href));
              } else {
                navigateDevice(url);
              }
              return;
            }
            if (!(getPaired() && url.origin === location.origin && url.pathname === location.pathname)) {
              navigateDevice(url);
            }
            return;
          }
          notice(scanStatus, "请扫描 Naro 电脑端「设备连接」里的配对二维码。");
        }
        nextFrame();
      });
      worker.addEventListener("error", () => fail("扫码功能未能加载，请关闭扫码窗口后重试。"));
      notice(scanStatus, "将电脑「设备连接」里的二维码对准取景框。");
      readFrame();
    } catch (problem) {
      fail(problem.name === "NotAllowedError"
        ? "请允许浏览器使用相机，或关闭扫码窗口后手动连接。"
        : "无法打开相机。可以使用手机系统相机扫码，或手动连接。");
    }
  }

  return {
    stopScanner,
    closeScanner,
    startScanner,
  };
}
