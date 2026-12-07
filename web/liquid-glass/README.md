# Liquid Glass UI in Naro Web

Naro uses the upstream `GlassButton` for actions, `GlassButtonGroup` for grouped toolbar controls, `GlassLens` for the usage tabs, and `GlassCard` for floating panels. Naro owns the labels, keyboard actions, form submissions and popovers. The upstream components supply the WebGL2 rendering, motion and CSS fallback. Conversation and settings panels use the neutral palette and spacing in `web/public/style.css`.

Run `npm ci` and `npm run build` in this directory to rebuild the assets in `web/public/vendor/`. The build fetches only the files it uses from the pinned [Liquid Glass UI revision](https://github.com/bilalgursen/liquid-glass/tree/a8f7f3608a6c4983092f3701b661b8524d1cb525). It serves the original component styles as a stylesheet and uses blob URLs for the SVG backdrop snapshots, as required by Naro's content security policy.

The relay and the local gateway embed the generated files. Their builds use the checked-in assets without a Node build or a CDN.
