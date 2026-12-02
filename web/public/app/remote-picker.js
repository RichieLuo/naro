// Remote folder & file browser dialog for Naro web client.
export function createRemotePicker({
  api,
  button,
  element,
  folderName,
  listedSessions,
  nativeProjects,
  sessionInput,
  t,
  REMOTE_FILE_ACCESS_NOTICE,
}) {
  function parsePathList(raw) {
    const seen = new Set();
    const list = [];
    for (const line of String(raw || "").split(/\r?\n/)) {
      const trimmed = line.trim();
      if (!trimmed || seen.has(trimmed)) continue;
      seen.add(trimmed);
      list.push(trimmed);
      if (list.length >= 16) break;
    }
    return list;
  }

  function formatByteCount(bytes) {
    if (!Number.isFinite(bytes) || bytes < 1024) return `${bytes || 0} B`;
    const kb = bytes / 1024;
    return kb < 1024 ? `${kb.toFixed(1)} KB` : `${(kb / 1024).toFixed(1)} MB`;
  }

  function knownRecentFolders() {
    const seen = new Set();
    const folders = [];
    for (const session of listedSessions()) {
      const cwd = session.cwd?.trim();
      if (cwd && !seen.has(cwd)) { seen.add(cwd); folders.push(cwd); }
      if (folders.length >= 100) break;
    }
    return folders;
  }

  function relativeDisplayPath(fullPath, roots) {
    for (const root of roots) {
      if (!root) continue;
      const prefix = root.endsWith("/") || root.endsWith("\\") ? root : `${root}/`;
      if (fullPath.startsWith(prefix)) return fullPath.slice(prefix.length);
    }
    return fullPath;
  }

  function openRemotePathPicker({mode, cwd = "", roots = [], selected = [], onChange}) {
    const maxSelection = 16;
    const dialog = element("dialog", "", "app-dialog session-dialog remote-path-dialog");
    const picked = [...parsePathList(selected.join("\n"))];
    let tab = mode === "directories" ? "known" : "search";
    let currentDir = (cwd || roots[0] || "").trim();
    let parentDir = null;
    let homeDir = null;
    let includeHidden = false;
    let browserFilter = "";
    let searchQuery = "";
    let searchTimer = 0;
    let revision = 0;

    const header = element("div", "", "dialog-head");
    const title = element("h2", t(mode === "directories" ? "选择电脑上的目录" : "选择电脑上的文件"));
    const closeBtn = button(t("完成"), "primary", () => finish());
    closeBtn.type = "button";
    header.append(title, closeBtn);

    const tabs = element("div", "", "remote-picker-tabs");
    const primaryTab = button(
      t(mode === "directories" ? "已知目录" : "搜索工作区"),
      "secondary",
      () => { tab = mode === "directories" ? "known" : "search"; renderBody(); }
    );
    primaryTab.type = "button";
    const browseTab = button(
      t(mode === "directories" ? "浏览电脑文件夹" : "按目录浏览"),
      "secondary",
      () => { tab = "browse"; renderBody(); }
    );
    browseTab.type = "button";
    tabs.append(primaryTab, browseTab);

    const summary = element("div", "", "remote-picker-summary");
    const content = element("div", "", "remote-picker-body");

    dialog.append(header, tabs, summary, content);
    document.body.append(dialog);

    const sync = () => {
      onChange([...picked]);
      renderSummary();
    };

    const togglePath = (path) => {
      const idx = picked.indexOf(path);
      if (idx >= 0) picked.splice(idx, 1);
      else if (picked.length < maxSelection) picked.push(path);
      sync();
    };

    const renderSummary = () => {
      summary.textContent = mode === "directories"
        ? t("已选目录 ({count}/{max})", {count: String(picked.length), max: String(maxSelection)})
        : t("已选文件 ({count}/{max})", {count: String(picked.length), max: String(maxSelection)});
    };

    const updateTabs = () => {
      const onPrimary = tab !== "browse";
      primaryTab.classList.toggle("is-active", onPrimary);
      browseTab.classList.toggle("is-active", !onPrimary);
    };

    const showPathError = (list, error, retry) => {
      const status = element("p", t(error.message), "session-hint");
      status.setAttribute("role", "status");
      list.replaceChildren(status);
      if (error.message === REMOTE_FILE_ACCESS_NOTICE) {
        const retryButton = button(t("重试"), "secondary", retry);
        retryButton.type = "button";
        list.append(retryButton);
      }
    };

    const renderKnownDirectories = () => {
      content.replaceChildren();
      const filter = sessionInput("", "search");
      filter.placeholder = t("搜索已知项目和文件夹");
      const list = element("div", "", "remote-picker-list");
      content.append(filter, list);

      const projects = nativeProjects().filter(p => p.roots?.length);
      const projectRoots = new Set(projects.flatMap(p => p.roots));
      const recents = knownRecentFolders().filter(folder => folder !== cwd && !projectRoots.has(folder));

      const draw = () => {
        list.replaceChildren();
        const q = filter.value.trim().toLowerCase();
        const rows = [];
        for (const project of projects) {
          for (const root of project.roots) {
            if (root === cwd) continue;
            const label = project.roots.length > 1 ? `${project.name} · ${folderName(root)}` : project.name;
            if (!q || label.toLowerCase().includes(q) || root.toLowerCase().includes(q)) {
              rows.push({label, path: root});
            }
          }
        }
        for (const folder of recents) {
          const label = folderName(folder) || folder;
          if (!q || label.toLowerCase().includes(q) || folder.toLowerCase().includes(q)) {
            rows.push({label, path: folder});
          }
        }
        if (!rows.length) {
          list.append(element("p", t("没有匹配项。"), "session-hint"));
          return;
        }
        for (const item of rows) {
          const checked = picked.includes(item.path);
          const disabled = !checked && picked.length >= maxSelection;
          const row = button("", `picker-option remote-picker-row${checked ? " is-selected" : ""}`, () => {
            togglePath(item.path);
            draw();
          });
          row.type = "button";
          row.disabled = disabled;
          const copy = element("span", "", "picker-option-copy");
          copy.append(element("strong", item.label), element("small", item.path));
          row.append(copy);
          if (checked) row.append(element("span", "✓", "picker-check"));
          list.append(row);
        }
      };
      filter.addEventListener("input", draw);
      draw();
    };

    const renderFileSearch = () => {
      content.replaceChildren();
      const validRoots = parsePathList(roots.join("\n"));
      const search = sessionInput(searchQuery, "search");
      search.placeholder = t("搜索工作区中的文件名或路径");
      const list = element("div", "", "remote-picker-list");
      content.append(search, list);

      if (!validRoots.length) {
        list.append(element("p", t("尚未选择工作目录，可直接按目录浏览电脑文件。"), "session-hint"));
        return;
      }

      const load = async () => {
        const current = ++revision;
        list.replaceChildren(element("p", t("正在搜索电脑文件…"), "session-hint"));
        try {
          const params = new URLSearchParams({
            roots: validRoots.join("\n"),
            q: searchQuery.trim(),
            limit: "80",
          });
          const data = await api(`/fs/search?${params}`);
          if (current !== revision) return;
          const items = data.items || [];
          const drawItems = () => {
            list.replaceChildren();
            if (!items.length) {
              list.append(element("p", t(searchQuery.trim() ? "没有找到匹配的文件。" : "当前工作区没有可选文件。"), "session-hint"));
              return;
            }
            for (const item of items) {
              const checked = picked.includes(item.path);
              const disabled = Boolean(item.too_large) || (!checked && picked.length >= maxSelection);
              const row = button("", `picker-option remote-picker-row${checked ? " is-selected" : ""}`, () => {
                togglePath(item.path);
                drawItems();
              });
              row.type = "button";
              row.disabled = disabled;
              const prefix = validRoots.length > 1 ? `${folderName(item.root)}/` : "";
              const copy = element("span", "", "picker-option-copy");
              copy.append(element("strong", item.name));
              copy.append(element("small", `${prefix}${item.relative} · ${item.too_large ? t("超过 1 MiB") : formatByteCount(item.size)}`));
              row.append(copy);
              if (checked) row.append(element("span", "✓", "picker-check"));
              list.append(row);
            }
            if (data.truncated) list.append(element("p", t("结果较多，输入关键词可进一步筛选。"), "session-hint"));
          };
          drawItems();
        } catch (error) {
          if (current !== revision) return;
          showPathError(list, error, load);
        }
      };

      search.addEventListener("input", () => {
        searchQuery = search.value;
        clearTimeout(searchTimer);
        searchTimer = setTimeout(load, 200);
      });
      load();
    };

    const renderBrowser = () => {
      content.replaceChildren();
      const pathBar = element("div", "", "remote-browser-head");
      const pathLabel = element("code", currentDir || t("主目录"));
      const nav = element("div", "", "session-inline-actions");
      const filter = sessionInput(browserFilter, "search");
      filter.placeholder = t("筛选当前目录");
      const list = element("div", "", "remote-picker-list");
      pathBar.append(pathLabel, nav);
      content.append(pathBar, filter, list);

      let entries = [];
      let truncated = false;

      const drawEntries = () => {
        list.replaceChildren();
        const q = browserFilter.trim().toLowerCase();
        const visible = q ? entries.filter(e => e.name.toLowerCase().includes(q)) : entries;
        if (!visible.length) {
          list.append(element("p", t(q ? "没有匹配项。" : (mode === "directories" ? "此目录下没有子文件夹。" : "空文件夹")), "session-hint"));
          return;
        }
        for (const entry of visible) {
          if (entry.dir) {
            const wrap = element("div", "", "remote-browser-row");
            const open = button("", "picker-option remote-picker-row", () => {
              currentDir = entry.path;
              browserFilter = "";
              filter.value = "";
              loadDir();
            });
            open.type = "button";
            const copy = element("span", "", "picker-option-copy");
            copy.append(element("strong", `📁 ${entry.name}`));
            open.append(copy, element("span", "›", "remote-browser-chevron"));
            wrap.append(open);
            if (mode === "directories") {
              const checked = picked.includes(entry.path);
              const pickBtn = button(checked ? "✓" : "+", checked ? "primary remote-pick-btn" : "secondary remote-pick-btn", () => {
                togglePath(entry.path);
                drawNav();
                drawEntries();
              });
              pickBtn.type = "button";
              pickBtn.disabled = !checked && picked.length >= maxSelection;
              pickBtn.title = t(checked ? "移除" : "添加");
              wrap.append(pickBtn);
            }
            list.append(wrap);
          } else if (mode === "files") {
            const checked = picked.includes(entry.path);
            const disabled = Boolean(entry.too_large) || (!checked && picked.length >= maxSelection);
            const row = button("", `picker-option remote-picker-row${checked ? " is-selected" : ""}`, () => {
              togglePath(entry.path);
              drawEntries();
            });
            row.type = "button";
            row.disabled = disabled;
            const copy = element("span", "", "picker-option-copy");
            copy.append(element("strong", entry.name));
            copy.append(element("small", entry.too_large ? t("超过 1 MiB") : formatByteCount(entry.size)));
            row.append(copy);
            if (checked) row.append(element("span", "✓", "picker-check"));
            list.append(row);
          }
        }
        if (truncated) list.append(element("p", t("内容较多，仅显示前 500 项。"), "session-hint"));
      };

      const drawNav = () => {
        nav.replaceChildren();
        if (parentDir) {
          const up = button(t("上一级"), "secondary", () => { currentDir = parentDir; browserFilter = ""; filter.value = ""; loadDir(); });
          up.type = "button";
          nav.append(up);
        }
        if (homeDir && homeDir !== currentDir) {
          const home = button(t("主目录"), "secondary", () => { currentDir = homeDir; browserFilter = ""; filter.value = ""; loadDir(); });
          home.type = "button";
          nav.append(home);
        }
        if (cwd && cwd !== currentDir) {
          const ws = button(t("工作区"), "secondary", () => { currentDir = cwd; browserFilter = ""; filter.value = ""; loadDir(); });
          ws.type = "button";
          nav.append(ws);
        }
        const hiddenBtn = button(t("显示隐藏项"), includeHidden ? "primary" : "secondary", () => {
          includeHidden = !includeHidden;
          loadDir();
        });
        hiddenBtn.type = "button";
        nav.append(hiddenBtn);
        if (mode === "directories" && currentDir) {
          const checked = picked.includes(currentDir);
          const addHere = button(
            t(checked ? "已添加当前目录（点击移除）" : "添加当前目录"),
            checked ? "secondary" : "primary",
            () => { togglePath(currentDir); drawNav(); }
          );
          addHere.type = "button";
          addHere.disabled = !checked && picked.length >= maxSelection;
          nav.append(addHere);
        }
      };

      const loadDir = async () => {
        const current = ++revision;
        nav.replaceChildren();
        filter.disabled = true;
        list.replaceChildren(element("p", t("正在读取电脑目录…"), "session-hint"));
        try {
          const params = new URLSearchParams({
            only_dirs: mode === "directories" ? "true" : "false",
            include_hidden: includeHidden ? "true" : "false",
          });
          if (currentDir) params.set("path", currentDir);
          const data = await api(`/fs/list?${params}`);
          if (current !== revision) return;
          currentDir = data.path || currentDir;
          parentDir = data.parent || null;
          homeDir = data.home || null;
          entries = data.entries || [];
          truncated = Boolean(data.truncated);
          pathLabel.textContent = currentDir;
          filter.disabled = false;
          drawNav();
          drawEntries();
        } catch (error) {
          if (current !== revision) return;
          showPathError(list, error, loadDir);
          if (currentDir && error.message !== REMOTE_FILE_ACCESS_NOTICE) {
            const reset = button(t("回到主目录"), "secondary", () => { currentDir = ""; loadDir(); });
            reset.type = "button";
            list.append(reset);
          }
        }
      };

      filter.addEventListener("input", () => {
        browserFilter = filter.value;
        drawEntries();
      });
      loadDir();
    };

    const renderBody = () => {
      clearTimeout(searchTimer);
      revision += 1;
      updateTabs();
      renderSummary();
      if (tab === "browse") renderBrowser();
      else if (mode === "directories") renderKnownDirectories();
      else renderFileSearch();
    };

    const finish = () => {
      clearTimeout(searchTimer);
      revision += 1;
      if (dialog.open) dialog.close();
      dialog.remove();
    };

    dialog.addEventListener("cancel", event => { event.preventDefault(); finish(); });
    dialog.addEventListener("click", event => { if (event.target === dialog) finish(); });
    renderBody();
    dialog.showModal();
  }


  return {
    parsePathList,
    formatByteCount,
    knownRecentFolders,
    relativeDisplayPath,
    openRemotePathPicker,
  };
}
