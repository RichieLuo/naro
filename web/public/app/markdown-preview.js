// Markdown rendering, file preview dialog, chat image cache & workspace thumbnails.
export function createMarkdownPreview({
  $,
  api,
  conversation,
  copyTextButton,
  element,
  notice,
  openInNewTab,
  renderList,
  scopedAsset,
  setText,
  t,
  REMOTE_FILE_ACCESS_NOTICE,
  onRemoteFileAccessChanged,
}) {
  const filePreviewDialog = $("file-preview");
  let filePreview = null;
  // A page is bound to one device. Keep image bytes in memory for its pairing only.
  const chatImages = new Map();
  const chatImageRequests = new Map();
  const chatImageLimit = 64;
  const chatImageByteLimit = 48 * 1024 * 1024;
  let chatImageBytes = 0;
  let remoteFileAccess;
  const workspaceImageThumbnails = new WeakMap();
  const pendingThumbnails = new WeakMap();
  const thumbnailUrls = new WeakMap();
  const visualizationLoaders = new WeakMap();
  const thumbnailObserver = new IntersectionObserver(entries => {
    for (const {target, isIntersecting} of entries) {
      if (!isIntersecting) continue;
      const load = pendingThumbnails.get(target);
      stopObservingThumbnail(target);
      if (target.isConnected) load?.();
    }
  }, {rootMargin: "240px"});

  function appendInline(node, text) {
    for (const part of text.split(/(`[^`\r\n]+`|\*\*[^*\r\n]+\*\*)/)) {
      if (part.startsWith("`") && part.endsWith("`") && part.length > 2) {
        node.append(element("code", part.slice(1, -1)));
      } else if (part.startsWith("**") && part.endsWith("**") && part.length > 4) {
        node.append(element("strong", part.slice(2, -2)));
      } else {
        node.append(part);
      }
    }
  }

  function markup(text) {
    const wrapper = element("div", "", "message-text");
    for (const [index, block] of text.split(/^ {0,3}```[^\r\n]*\r?$/m).entries()) {
      if (index % 2) {
        const pre = element("pre");
        pre.append(element("code", block.replace(/^\r?\n/, "")));
        wrapper.append(pre);
        continue;
      }
      let paragraph = null;
      let list = null;
      for (const line of block.split(/\r?\n/)) {
        const heading = line.match(/^ {0,3}(#{1,6})[ \t]+(.+)$/);
        const item = line.match(/^ {0,3}([-+*]|\d{1,9}[.)])[ \t]+(.+)$/);
        if (heading || !line.trim()) {
          paragraph = list = null;
          if (heading) {
            const title = element("h" + Math.min(heading[1].length + 1, 5));
            appendInline(title, heading[2]);
            wrapper.append(title);
          }
        } else if (item) {
          paragraph = null;
          const type = item[1].length > 1 ? "ol" : "ul";
          if (list?.localName !== type) {
            list = element(type);
            if (type === "ol") list.start = parseInt(item[1], 10);
            wrapper.append(list);
          }
          const row = element("li");
          appendInline(row, item[2]);
          list.append(row);
        } else {
          list = null;
          if (!paragraph) {
            paragraph = element("p");
            wrapper.append(paragraph);
          } else {
            paragraph.append("\n");
          }
          appendInline(paragraph, line);
        }
      }
    }
    return addCodeCopyButtons(wrapper);
  }

  function renderedMarkup(text, html, references = []) {
    if (typeof html !== "string") return markup(text);
    const body = element("div", "", "message-text rendered-message");
    body.innerHTML = html;
    const referencesByURL = new Map();
    for (const reference of references) {
      if (!localFilePreviewPath(reference.url)) continue;
      const group = referencesByURL.get(reference.url) || [];
      group.push(reference);
      referencesByURL.set(reference.url, group);
    }
    for (const link of body.querySelectorAll("a")) {
      const href = link.getAttribute("href");
      if (href?.startsWith("/api/")) link.href = scopedAsset(href);
      configurePreviewLink(link, href, link.textContent.trim());
      const reference = referencesByURL.get(href)?.shift();
      if (reference?.visualization) link.after(visualizationFrame(localFilePreviewPath(href), reference.label));
    }
    return addCodeCopyButtons(body);
  }

  function visualizationFrame(path, name) {
    const surface = element("span", "", "reply-visualization");
    const status = element("span", "", "reply-visualization-status");
    status.setAttribute("role", "status");
    let frame;
    function showStatus(text) {
      setText(status, text ? t(text) : "");
      status.hidden = !text;
    }
    function load(allowed) {
      frame?.remove();
      frame = null;
      surface.append(status);
      if (allowed === false) {
        showStatus(REMOTE_FILE_ACCESS_NOTICE);
        return;
      }
      showStatus("正在读取文件…");
      const viewer = element("iframe");
      viewer.title = name;
      viewer.loading = "lazy";
      viewer.setAttribute("sandbox", "allow-scripts");
      viewer.addEventListener("load", async () => {
        if (frame !== viewer || !viewer.isConnected) return;
        try {
          const data = await api(path + "/visualization", undefined, {quiet: true});
          if (typeof data?.html !== "string") throw new Error(t("文件预览已失效，请刷新会话。"));
          if (frame !== viewer || !viewer.isConnected) return;
          viewer.contentWindow?.postMessage({naroVisualization: data.html}, "*");
          showStatus("");
        } catch (error) {
          if (frame !== viewer) return;
          viewer.remove();
          showStatus(error.message);
        }
      }, {once: true});
      viewer.src = "/visualization-frame.html";
      frame = viewer;
      surface.prepend(viewer);
    }
    visualizationLoaders.set(surface, load);
    load(remoteFileAccess);
    return surface;
  }

  function localFilePreviewPath(href) {
    return href?.match(/^\/api(\/file-previews\/[a-f0-9]{64})$/)?.[1];
  }

  function chatImagePath(href) {
    return href?.match(/^\/api(\/previews\/(?:[a-f0-9]{64}|inline-[a-f0-9]{32}(?:[a-f0-9]{32})?)|\/runs\/[\w-]+\/images\/\d+)$/)?.[1];
  }

  function isWorkspaceImage(path) {
    return path?.startsWith("/previews/") && !path.startsWith("/previews/inline-");
  }

  function cachedChatImage(path) {
    const image = chatImages.get(path);
    if (image) {
      chatImages.delete(path);
      chatImages.set(path, image);
    }
    return image;
  }

  function removeChatImage(path) {
    chatImageBytes -= chatImages.get(path)?.size ?? 0;
    chatImages.delete(path);
  }

  function clearChatImages(matches = () => true) {
    for (const path of chatImages.keys()) if (matches(path)) removeChatImage(path);
    for (const path of chatImageRequests.keys()) if (matches(path)) chatImageRequests.delete(path);
  }

  function requestChatImage(path, {refresh = false, quiet = false} = {}) {
    if (refresh) removeChatImage(path);
    const pending = chatImageRequests.get(path);
    if (pending) return pending;

    const request = api(path, undefined, {binary: true, quiet}).then(image => {
      if (chatImageRequests.get(path) !== request) return;
      if (!image.type.startsWith("image/") || !image.size) throw new Error("原图不存在或暂时无法预览");
      if (image.size <= chatImageByteLimit) {
        while (chatImages.size >= chatImageLimit || chatImageBytes + image.size > chatImageByteLimit) {
          removeChatImage(chatImages.keys().next().value);
        }
        chatImages.set(path, image);
        chatImageBytes += image.size;
      }
      return image;
    }).finally(() => {
      if (chatImageRequests.get(path) === request) chatImageRequests.delete(path);
    });
    chatImageRequests.set(path, request);
    return request;
  }

  function updateRemoteFileAccess(allowed) {
    if (typeof allowed !== "boolean" || allowed === remoteFileAccess) return;
    const previous = remoteFileAccess;
    remoteFileAccess = allowed;
    onRemoteFileAccessChanged(allowed);
    if (!allowed) {
      clearChatImages(isWorkspaceImage);
      if (isWorkspaceImage(filePreview?.path)) filePreviewDialog.close();
    }
    if (!allowed || previous === false) {
      for (const surface of conversation.querySelectorAll(".reply-visualization")) {
        visualizationLoaders.get(surface)?.(allowed);
      }
    }
    if (!allowed || previous === false) {
      for (const link of $("workspace").querySelectorAll("a[data-workspace-image]")) {
        workspaceImageThumbnails.get(link)?.();
      }
    }
  }

  function configurePreviewLink(link, href, name) {
    const image = chatImagePath(href);
    const path = image || localFilePreviewPath(href);
    if (!path || image) openInNewTab(link);
    if (!path) return;
    link.setAttribute("aria-haspopup", "dialog");
    link.addEventListener("click", event => {
      if (image && (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey)) return;
      event.preventDefault();
      // A touch tap can leave the conversation focused. Avoid restoring it on close.
      if (!filePreviewDialog.open && event.detail > 0 && document.activeElement === conversation) {
        conversation.blur();
      }
      loadFilePreview(path, false, name);
    });
  }

  async function loadFilePreview(path, source = false, name = "", force = false) {
    if (filePreview?.imageUrl) URL.revokeObjectURL(filePreview.imageUrl);
    const preview = {path, source, name, file: null, imageUrl: null};
    filePreview = preview;
    const image = !path.startsWith("/file-previews/");
    const cached = image && !force && cachedChatImage(path);
    const status = $("file-preview-notice");
    const refresh = $("file-preview-refresh");
    setText($("file-preview-title"), (image && name) || t("文件预览"));
    $("file-preview-content").replaceChildren();
    $("file-preview-copy").replaceChildren();
    $("file-preview-modes").hidden = true;
    refresh.disabled = true;
    notice(status, cached ? "" : "正在读取文件…");
    if (!filePreviewDialog.open) filePreviewDialog.showModal();
    try {
      const file = image ? cached || await requestChatImage(path, {refresh: force}) : await api(path);
      if (!file || filePreview !== preview || !filePreviewDialog.open) return;
      notice(status, "");
      if (image) {
        const img = element("img", "", "file-preview-image");
        img.alt = name;
        img.addEventListener("error", () => {
          if (chatImages.get(path) === file) removeChatImage(path);
          if (filePreview === preview && filePreviewDialog.open) notice(status, "原图不存在或暂时无法预览");
        }, {once: true});
        preview.imageUrl = URL.createObjectURL(file);
        img.src = preview.imageUrl;
        $("file-preview-content").replaceChildren(img);
        $("file-preview-scroll").scrollTo(0, 0);
        return;
      }
      preview.file = file;
      setText($("file-preview-title"), file.name);
      $("file-preview-copy").append(copyTextButton(file.text, "复制文件内容", () =>
        notice(status, "选中文件内容即可复制。")));
      showFilePreview(source);
    } catch (error) {
      if (filePreview === preview && filePreviewDialog.open) notice(status, error.message);
    } finally {
      if (filePreview === preview) refresh.disabled = false;
    }
  }

  function showFilePreview(source) {
    const {file} = filePreview;
    if (!file) return;
    filePreview.source = source;
    const canRender = typeof file.html === "string";
    $("file-preview-modes").hidden = !canRender;
    $("file-preview-rendered").setAttribute("aria-pressed", String(!source));
    $("file-preview-source").setAttribute("aria-pressed", String(source));
    const content = $("file-preview-content");
    if (canRender && !source) {
      content.replaceChildren(renderedMarkup(file.text, file.html));
    } else if (typeof file.code_html === "string") {
      const pre = element("pre", "", "file-preview-raw");
      const code = document.createElement("code");
      code.innerHTML = file.code_html;
      pre.append(code);
      content.replaceChildren(pre);
    } else {
      content.replaceChildren(element("pre", file.text, "file-preview-raw"));
    }
    $("file-preview-scroll").scrollTo(0, 0);
  }

  $("file-preview-close").addEventListener("click", () => filePreviewDialog.close());
  $("file-preview-refresh").addEventListener("click", () => loadFilePreview(filePreview.path, filePreview.source, filePreview.name, true));
  $("file-preview-rendered").addEventListener("click", () => showFilePreview(false));
  $("file-preview-source").addEventListener("click", () => showFilePreview(true));
  filePreviewDialog.addEventListener("close", () => {
    if (filePreviewDialog.open) return;
    if (filePreview?.imageUrl) URL.revokeObjectURL(filePreview.imageUrl);
    filePreview = null;
    $("file-preview-content").replaceChildren();
    $("file-preview-copy").replaceChildren();
    notice($("file-preview-notice"), "");
  });

  function addCodeCopyButtons(body) {
    for (const code of body.querySelectorAll("pre > code")) {
      const pre = code.parentElement;
      const block = element("div", "", "code-block");
      const toolbar = element("div", "", "code-block-toolbar");
      toolbar.append(copyTextButton(code.textContent.replace(/\r?\n$/, ""), "复制代码"));
      pre.replaceWith(block);
      block.append(toolbar, pre);
    }
    return body;
  }


  function previewImages(previews, gallery = element("div", "", "reply-previews")) {
    renderList(gallery, previews.map(preview => [preview.url, preview.name, () => {
      const link = element("a", "", "reply-preview");
      link.href = scopedAsset(preview.url);
      configurePreviewLink(link, preview.url, preview.name);
      loadImageThumbnail(link, preview.url, preview.name);
      return link;
    }]));
    return gallery;
  }

  function stopObservingThumbnail(image) {
    thumbnailObserver.unobserve(image);
    pendingThumbnails.delete(image);
  }

  function releaseThumbnails(root) {
    for (const image of root.querySelectorAll("img[data-chat-thumbnail]")) {
      stopObservingThumbnail(image);
      const url = thumbnailUrls.get(image);
      if (url) {
        thumbnailUrls.delete(image);
        URL.revokeObjectURL(url);
        image.removeAttribute("src");
      }
      delete image.dataset.chatThumbnail;
    }
  }

  function loadImageThumbnail(link, href, name, unavailable) {
    const path = chatImagePath(href);
    const title = link.getAttribute("title");
    const className = link.className;
    const render = () => {
      releaseThumbnails(link);
      link.className = className;
      if (title !== null) link.title = title;
      const image = element("img");
      image.alt = name;
      link.replaceChildren(image);
      const failed = error => {
        if (image.parentNode !== link) return;
        if (isWorkspaceImage(path) && error?.status === 403) {
          link.removeAttribute("title");
          link.className = "sent-image-unavailable remote-image-access-notice";
          const status = element("span", t(REMOTE_FILE_ACCESS_NOTICE));
          status.setAttribute("role", "status");
          link.replaceChildren(status, element("span", t("重试"), "remote-image-access-retry"));
        } else if (unavailable) {
          link.replaceWith(unavailable());
        }
      };
      if (!path) {
        image.loading = "lazy";
        image.addEventListener("error", failed, {once: true});
        image.src = scopedAsset(href);
        return;
      }
      image.dataset.chatThumbnail = "";
      const show = blob => {
        if (!blob || !image.hasAttribute("data-chat-thumbnail")) return;
        const url = URL.createObjectURL(blob);
        thumbnailUrls.set(image, url);
        image.addEventListener("error", () => {
          if (thumbnailUrls.get(image) !== url) return;
          releaseThumbnails(link);
          if (chatImages.get(path) === blob) removeChatImage(path);
          failed();
        }, {once: true});
        image.src = url;
      };
      const cached = cachedChatImage(path);
      if (cached) show(cached);
      else {
        pendingThumbnails.set(image, () => {
          const ready = cachedChatImage(path);
          if (ready) show(ready);
          else void requestChatImage(path, {quiet: true}).then(show, failed);
        });
        thumbnailObserver.observe(image);
      }
    };
    if (isWorkspaceImage(path)) {
      link.dataset.workspaceImage = "";
      workspaceImageThumbnails.set(link, render);
    }
    render();
  }


  function resetRemoteFileAccess() {
    remoteFileAccess = undefined;
  }

  return {
    filePreviewDialog,
    appendInline,
    markup,
    renderedMarkup,
    localFilePreviewPath,
    chatImagePath,
    isWorkspaceImage,
    cachedChatImage,
    removeChatImage,
    clearChatImages,
    requestChatImage,
    updateRemoteFileAccess,
    resetRemoteFileAccess,
    configurePreviewLink,
    loadFilePreview,
    showFilePreview,
    addCodeCopyButtons,
    previewImages,
    stopObservingThumbnail,
    releaseThumbnails,
    loadImageThumbnail,
  };
}
