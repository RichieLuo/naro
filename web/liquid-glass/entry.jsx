import {useLayoutEffect, useState} from "react";
import {createPortal} from "react-dom";
import {createRoot} from "react-dom/client";
import {GlassButton} from "./.upstream/glass-button";
import {GlassButtonGroup} from "./.upstream/glass-button-group";
import {GlassCard} from "./.upstream/glass-card";
import {GlassLens} from "./.upstream/glass-lens";

// Use the component's slot on Naro's existing element. Its label, focus,
// native form behavior and listeners belong to the workspace, outside React.
function ExistingControl({host, children, className, "data-glass-host": glassHost}) {
  useLayoutEffect(() => {
    const classes = className.trim().split(/\s+/).filter(name => !host.classList.contains(name));
    host.classList.add(...classes);
    host.setAttribute("data-glass-host", glassHost);
    return () => {
      host.classList.remove(...classes);
      host.removeAttribute("data-glass-host");
    };
  }, [host, className, glassHost]);
  return createPortal(children, host);
}

function Surface({host}) {
  useLayoutEffect(() => {
    host.setAttribute("data-glass-skip", "");
    host.setAttribute("data-naro-glass-mounted", "");
    return () => {
      host.removeAttribute("data-glass-skip");
      host.removeAttribute("data-naro-glass-mounted");
    };
  }, [host]);
  // Use GlassDialog's backdrop blur on surfaces that open over text.
  const pane = host.matches("dialog, .model-panel, .agent-popover");
  return createPortal(
    <GlassCard aria-hidden="true" blur={pane ? 10.25 : undefined}
      className="pointer-events-none absolute -inset-px -z-10 rounded-[inherit]" />,
    host,
  );
}

function Tabs({host}) {
  const [selected, setSelected] = useState(null);
  useLayoutEffect(() => {
    const sync = () => {
      const active = host.querySelector('[role="tab"][aria-selected="true"]');
      for (const highlight of host.querySelectorAll(".usage-tab-highlight")) {
        highlight.toggleAttribute("data-glass-highlight", highlight.parentElement === active);
      }
      setSelected(active?.dataset.usageSection ?? null);
    };
    const observer = new MutationObserver(sync);
    observer.observe(host, {subtree: true, attributes: true, attributeFilter: ["aria-selected"]});
    sync();
    return () => observer.disconnect();
  }, [host]);
  return createPortal(<GlassLens value={selected} />, host);
}

export function mountGlass() {
  const controls = Array.from(document.querySelectorAll("[data-naro-glass-button]"));
  const surfaces = Array.from(document.querySelectorAll("[data-naro-glass-card]"));
  const groups = Array.from(document.querySelectorAll("[data-naro-glass-group]"));
  const usageTabs = document.getElementById("usage-tabs");
  const accessibility = [matchMedia("(forced-colors: active)"), matchMedia("(prefers-reduced-transparency: reduce)")];
  const root = createRoot(document.createDocumentFragment());
  const interactive = host => !host.closest("[inert]");
  function update() {
    if (accessibility.some(query => query.matches)) {
      root.render(null);
      return;
    }
    root.render(<>
      {controls.filter(interactive).map(host => {
        const primary = host.dataset.naroGlassButton === "primary";
        return (
          <GlassButton key={host.id} asChild size="md" pull={false} material={primary ? "tinted" : "clear"}
            className={primary ? "bg-[var(--action)] text-[color:var(--action-ink)]" : ""}>
            <ExistingControl host={host} />
          </GlassButton>
        );
      })}
      {groups.filter(interactive).map(host => (
        <GlassButtonGroup key={host.id} size="lg" material="clear" tint={0.3}
          render={<ExistingControl host={host} />} />
      ))}
      {surfaces.filter(interactive).map(host => <Surface key={host.id} host={host} />)}
      {usageTabs && <Tabs host={usageTabs} />}
    </>);
  }
  // The mobile drawer covers an inert conversation. Its controls must not
  // melt into glass on the covered view, which shares their screen coordinates.
  const observer = new MutationObserver(update);
  for (const id of ["rail", "chat-page"]) {
    observer.observe(document.getElementById(id), {attributes: true, attributeFilter: ["inert"]});
  }
  accessibility.forEach(query => query.addEventListener("change", update));
  update();
}
