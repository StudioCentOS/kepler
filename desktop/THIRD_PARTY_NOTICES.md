# Third-party notices

yoji is licensed under the Apache License 2.0 (see [LICENSE](LICENSE) and [NOTICE](NOTICE)), except for its name, logo and icons ([TRADEMARKS.md](TRADEMARKS.md)). The Mac app includes the third-party software and assets below. Each one stays under its own license.

The package list at the end is generated, and so is [`licenses/THIRD_PARTY_LICENSES.txt`](licenses/THIRD_PARTY_LICENSES.txt), which holds each listed package's own licence and notice files. To refresh both after a dependency change, run `pnpm notices` after `pnpm install`; the tests fail while either is stale. Everything above the list is written by hand.

The Mac app ships this file, LICENSE, NOTICE, `THIRD_PARTY_LICENSES.txt`, the LGPL-3.0 and GPL-3.0 texts and both font licences in `yoji.app/Contents/Resources/licenses/`, and shows them under **yoji › Acknowledgements**.

Every download also ships `resources/backend`, the Convex functions and the packages yoji uses to set itself up on a Convex deployment from a deploy key. Those packages are listed under "Shipped in resources/backend" below. With esbuild comes its binary for the computer the app was built for, the `@esbuild/<platform>` package (for example `@esbuild/darwin-arm64` or `@esbuild/win32-x64`), Copyright (c) 2020 Evan Wallace, under the same MIT License as esbuild.

## Fonts

| Font | Files | Copyright | License |
| --- | --- | --- | --- |
| Inter | `src/renderer/src/assets/fonts/InterVariable.woff2` | Copyright (c) 2016 The Inter Project Authors (<https://github.com/rsms/inter>) | SIL Open Font License 1.1. Full text in [`Inter-OFL.txt`](src/renderer/src/assets/fonts/Inter-OFL.txt) |
| Geist Mono | `src/renderer/src/assets/fonts/GeistMonoVariable.woff2` | Copyright 2024 The Geist Project Authors (<https://github.com/vercel/geist-font>) | SIL Open Font License 1.1. Full text in [`GeistMono-OFL.txt`](src/renderer/src/assets/fonts/GeistMono-OFL.txt) |

Both fonts are bundled unmodified.

## Icons: lucide-react

yoji draws its project icons and the Settings gear with [Lucide](https://lucide.dev) (`lucide-react`), Copyright (c) 2026 Lucide Icons and Contributors, under the ISC License. Its license text is in the package and at <https://github.com/lucide-icons/lucide/blob/main/LICENSE>.

## Agent skills adapted from Apache-2.0 works

The specialist agent skills in `src/server/brain/specialistSkills/` (`frontend.ts`) are rewrites, not copies, of ideas and structure from the works below. Each skill names its sources, licence and the date read in its own "Sources and licence" section. None of these repositories ships a NOTICE file (checked 2026-12-04). Documents of other publishers (OWASP, PostgreSQL, Google Cloud blog, web.dev, Anthropic, Playwright) are cited as facts with a link; no text was copied from them.

| Work | Source | License |
| --- | --- | --- |
| gemini-frontend-design | <https://github.com/google-gemini/demolab> (commit 6a5e364) | Apache-2.0 |
| DESIGN.md format specification | <https://github.com/google-labs-code/design.md> (commit db977b3) | Apache-2.0 |
| extract-design-md and enhance-prompt | <https://github.com/google-labs-code/stitch-skills> (commit 1554597) | Apache-2.0 |
| a11y-debugging | <https://github.com/ChromeDevTools/chrome-devtools-mcp> (commit dff6128) | Apache-2.0 |
| modern-web-guidance | <https://github.com/GoogleChrome/modern-web-guidance> (commit 9eb7c28) | Apache-2.0 |

## Third-party marks

The logos of the services and model companies yoji connects to are in `src/shared/brands`, unchanged from each company's published logo. They belong to their owners and aren't licensed under the Apache License 2.0. [TRADEMARKS.md](TRADEMARKS.md#third-party-marks) lists them and says how yoji uses them.

## Icons and images drawn for yoji

yoji's own marks, the app icon, the menu bar glyph and the blossom, were made for yoji and are Firecrawl's trademarks. They aren't licensed under the Apache License 2.0. [TRADEMARKS.md](TRADEMARKS.md) says what you may do with them and what a fork you publish replaces:

| What | Files |
| --- | --- |
| App icon and menu bar glyph | Not in this repository any more: replaced on 2026-12-17 by Kepler's own mark, see [brand/BRAND.md](../brand/BRAND.md) |
| yoji Agent's blossom mark | `src/shared/agentMark.ts`, `src/renderer/src/PetalLoader.tsx`, `convex/flower.ts`, `mobile/assets/agent-mark*.png` |

Everything else yoji draws was made for yoji and is part of yoji under the Apache License 2.0:

| What | Files |
| --- | --- |
| The Agents grid | `GridIcon` in `src/renderer/src/agentsUi.tsx` |
| The neutral agent glyph | `src/renderer/src/assets/agent-glyph.svg` |
| The line icons drawn inline in the app (status, priority, toolbar, Inbox, Documents, Captains, Settings and others) | `src/renderer/src/icons.tsx` and the components that draw them |

## PDF.js: pdfjs-dist

The document viewer uses [pdfjs-dist](https://github.com/mozilla/pdf.js), Mozilla's PDF.js, under the Apache License 2.0. Its license text is in the package and at <https://www.apache.org/licenses/LICENSE-2.0>.

## heic-to (LGPL-3.0)

yoji converts HEIC and HEIF photos you attach to JPEG with [heic-to](https://github.com/hoppergee/heic-to), © Hopper Gee, licensed under the GNU Lesser General Public License, version 3 or later. heic-to is a WebAssembly build of [libheif](https://github.com/strukturag/libheif) with the [libde265](https://github.com/strukturag/libde265) decoder, both also under LGPL-3.0.

How yoji uses it: `src/renderer/src/attachFiles.tsx` loads `heic-to/csp` with a dynamic `import()`. The build puts heic-to in a chunk of its own, `out/renderer/assets/heic-to-<hash>.js`, which loads only when you attach a HEIC or HEIF file. yoji does not modify heic-to.

What the LGPL asks of anyone who ships a yoji build, and how yoji meets it:

1. **Notice.** Say that the app uses heic-to and that heic-to is under the LGPL. This section does that, and it ships with the source.
2. **License texts.** Provide the LGPL-3.0 text and the GPL-3.0 text it builds on. Both are in this repository, [`licenses/LGPL-3.0.txt`](licenses/LGPL-3.0.txt) and [`licenses/GPL-3.0.txt`](licenses/GPL-3.0.txt) (also at <https://www.gnu.org/licenses/lgpl-3.0.txt> and <https://www.gnu.org/licenses/gpl-3.0.txt>), and the Mac app ships both in `Contents/Resources/licenses/` and shows them under yoji › Acknowledgements. The release workflow fails if either is missing from the app.
3. **Source of the library.** heic-to's source is at <https://github.com/hoppergee/heic-to> (the exact version is pinned in `package.json` and listed below). libheif's and libde265's sources are at the links above.
4. **Replacing the library.** You must be able to run yoji with a modified or different heic-to. yoji's complete source is in this repository, so you can:
   1. Point `heic-to` in `package.json` at your version (a version number, a git URL, or a local path such as `file:../heic-to`), or add an `overrides` entry for it in `pnpm-workspace.yaml`.
   2. Run `pnpm install`, then `pnpm build:mac` (see [Build the Mac app yourself](../README.md#omarchy-and-arch)).

   The new build loads your heic-to in place of the original. Your version needs to keep the `heicTo({ blob, type, quality })` function that `attachFiles.tsx` calls.

## Electron and Chromium

The Mac app runs on [Electron](https://github.com/electron/electron) (MIT), which includes Chromium and other open-source components. Their licenses come with every Electron build, in the `LICENSE` and `LICENSES.chromium.html` files of the Electron distribution.

## Packages

These packages ship in the Mac app. The first table is every production dependency. The second lists packages that `package.json` keeps under devDependencies because the build bundles them into the app.

<!-- notices:start -->

### Production dependencies (215)

| Package | Version | License | Source |
| --- | --- | --- | --- |
| @babel/helper-string-parser | 7.29.7 | MIT | <https://github.com/babel/babel> |
| @babel/helper-validator-identifier | 7.29.7 | MIT | <https://github.com/babel/babel> |
| @babel/parser | 7.29.9 | MIT | <https://github.com/babel/babel> |
| @babel/types | 7.29.8 | MIT | <https://github.com/babel/babel> |
| @codemirror/autocomplete | 6.20.4 | MIT | <https://code.haverbeke.berlin/codemirror/autocomplete> |
| @codemirror/commands | 6.11.2 | MIT | <https://code.haverbeke.berlin/codemirror/commands> |
| @codemirror/lang-css | 6.3.1 | MIT | <https://github.com/codemirror/lang-css> |
| @codemirror/lang-html | 6.4.12 | MIT | <https://code.haverbeke.berlin/codemirror/lang-html> |
| @codemirror/lang-javascript | 6.2.5 | MIT | <https://github.com/codemirror/lang-javascript> |
| @codemirror/lang-json | 6.0.2 | MIT | <https://github.com/codemirror/lang-json> |
| @codemirror/lang-markdown | 6.5.3 | MIT | <https://code.haverbeke.berlin/codemirror/lang-markdown> |
| @codemirror/language | 6.13.1 | MIT | <https://code.haverbeke.berlin/codemirror/language> |
| @codemirror/lint | 6.9.8 | MIT | <https://code.haverbeke.berlin/codemirror/lint> |
| @codemirror/search | 6.7.3 | MIT | <https://code.haverbeke.berlin/codemirror/search> |
| @codemirror/state | 6.7.6 | MIT | <https://code.haverbeke.berlin/codemirror/state> |
| @codemirror/streamparser | 6.0.0 | MIT | <https://code.haverbeke.berlin/codemirror/streamparser> |
| @codemirror/view | 6.44.2 | MIT | <https://code.haverbeke.berlin/codemirror/view> |
| @floating-ui/core | 1.8.0 | MIT | <https://github.com/floating-ui/floating-ui> |
| @floating-ui/dom | 1.8.0 | MIT | <https://github.com/floating-ui/floating-ui> |
| @floating-ui/utils | 0.2.12 | MIT | <https://github.com/floating-ui/floating-ui> |
| @lezer/common | 1.5.7 | MIT | <https://code.haverbeke.berlin/lezer/common> |
| @lezer/css | 1.3.9 | MIT | <https://code.haverbeke.berlin/lezer/css> |
| @lezer/highlight | 1.2.5 | MIT | <https://code.haverbeke.berlin/lezer/highlight> |
| @lezer/html | 1.3.13 | MIT | <https://github.com/lezer-parser/html> |
| @lezer/javascript | 1.5.7 | MIT | <https://code.haverbeke.berlin/lezer/javascript> |
| @lezer/json | 1.0.3 | MIT | <https://github.com/lezer-parser/json> |
| @lezer/lr | 1.4.13 | MIT | <https://code.haverbeke.berlin/lezer/lr> |
| @lezer/markdown | 1.8.3 | MIT | <https://code.haverbeke.berlin/lezer/markdown> |
| @marijn/find-cluster-break | 1.0.4 | MIT | <https://code.haverbeke.berlin/marijn/find-cluster-break> |
| @tiptap/core | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-blockquote | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-bold | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-bubble-menu | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-bullet-list | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-code | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-code-block | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-document | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-dropcursor | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-floating-menu | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-gapcursor | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-hard-break | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-heading | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-horizontal-rule | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-image | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-italic | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-link | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-list | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-list-item | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-list-keymap | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-ordered-list | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-paragraph | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-placeholder | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-strike | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-table | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-task-item | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-task-list | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-text | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extension-underline | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/extensions | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/pm | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/react | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/starter-kit | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @tiptap/suggestion | 3.32.0 | MIT | <https://github.com/ueberdosis/tiptap> |
| @types/body-parser | 2.2.0 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/connect | 3.4.38 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/d3-color | 3.1.3 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/d3-drag | 3.0.7 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/d3-interpolate | 3.0.4 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/d3-selection | 3.0.13 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/d3-transition | 3.0.9 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/d3-zoom | 3.0.9 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/express | 5.0.6 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/express-serve-static-core | 5.1.3 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/http-errors | 2.0.5 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/node | 24.19.2 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/qs | 6.15.1 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/range-parser | 1.2.7 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/react | 19.3.0 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/react-dom | 19.3.0 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/send | 1.2.1 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/serve-static | 2.2.0 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @types/use-sync-external-store | 0.0.6 | MIT | <https://github.com/DefinitelyTyped/DefinitelyTyped> |
| @xterm/addon-fit | 0.11.0 | MIT | <https://github.com/xtermjs/xterm.js/tree/master/addons/addon-fit> |
| @xterm/xterm | 6.0.0 | MIT | <https://github.com/xtermjs/xterm.js> |
| @xyflow/react | 13.0.3 | MIT | <https://github.com/xyflow/xyflow> |
| @xyflow/system | 1.0.1 | MIT | <https://github.com/xyflow/xyflow> |
| accepts | 2.0.0 | MIT | <https://github.com/jshttp/accepts> |
| argparse | 2.0.1 | Python-2.0 | <https://github.com/nodeca/argparse> |
| body-parser | 2.4.0 | MIT | <https://github.com/expressjs/body-parser> |
| border-beam | 1.4.1 | MIT | <https://github.com/Jakubantalik/Libraries.dev> |
| bot-avatars | 0.2.2 | MIT | <https://github.com/Jakubantalik/Libraries.dev> |
| builder-util-runtime | 9.7.0 | MIT | <https://github.com/electron-userland/electron-builder> |
| bytes | 3.1.2 | MIT | <https://github.com/visionmedia/bytes.js> |
| call-bind-apply-helpers | 1.0.2 | MIT | <https://github.com/ljharb/call-bind-apply-helpers> |
| call-bound | 1.0.4 | MIT | <https://github.com/ljharb/call-bound> |
| classcat | 5.0.5 | MIT | <https://github.com/jorgebucaran/classcat> |
| codemirror | 6.0.2 | MIT | <https://github.com/codemirror/basic-setup> |
| content-disposition | 2.0.1 | MIT | <https://github.com/jshttp/content-disposition> |
| content-type | 2.1.0 | MIT | <https://github.com/jshttp/content-type> |
| cookie | 0.7.2 | MIT | <https://github.com/jshttp/cookie> |
| cookie-signature | 1.2.2 | MIT | <https://github.com/visionmedia/node-cookie-signature> |
| crelt | 1.0.7 | MIT | <https://code.haverbeke.berlin/marijn/crelt> |
| csstype | 3.2.3 | MIT | <https://github.com/frenic/csstype> |
| d3-color | 3.1.1 | ISC | <https://github.com/d3/d3-color> |
| d3-dispatch | 3.0.2 | ISC | <https://github.com/d3/d3-dispatch> |
| d3-drag | 3.0.1 | ISC | <https://github.com/d3/d3-drag> |
| d3-ease | 3.0.2 | BSD-3-Clause | <https://github.com/d3/d3-ease> |
| d3-interpolate | 3.0.2 | ISC | <https://github.com/d3/d3-interpolate> |
| d3-selection | 3.0.1 | ISC | <https://github.com/d3/d3-selection> |
| d3-timer | 3.0.2 | ISC | <https://github.com/d3/d3-timer> |
| d3-transition | 3.0.2 | ISC | <https://github.com/d3/d3-transition> |
| d3-zoom | 3.0.1 | ISC | <https://github.com/d3/d3-zoom> |
| debug | 4.4.3 | MIT | <https://github.com/debug-js/debug> |
| depd | 2.0.0 | MIT | <https://github.com/dougwilson/nodejs-depd> |
| dunder-proto | 1.0.1 | MIT | <https://github.com/es-shims/dunder-proto> |
| ee-first | 1.1.1 | MIT | <https://github.com/jonathanong/ee-first> |
| encodeurl | 2.0.3 | MIT | <https://github.com/pillarjs/encodeurl> |
| es-define-property | 1.0.1 | MIT | <https://github.com/ljharb/es-define-property> |
| es-errors | 1.3.0 | MIT | <https://github.com/ljharb/es-errors> |
| es-object-atoms | 1.1.2 | MIT | <https://github.com/ljharb/es-object-atoms> |
| escape-html | 1.0.3 | MIT | <https://github.com/component/escape-html> |
| etag | 1.8.1 | MIT | <https://github.com/jshttp/etag> |
| express | 5.3.0 | MIT | <https://github.com/expressjs/express> |
| fast-equals | 5.4.4 | MIT | <https://github.com/planttheidea/fast-equals> |
| finalhandler | 2.1.1 | MIT | <https://github.com/pillarjs/finalhandler> |
| forwarded | 0.2.0 | MIT | <https://github.com/jshttp/forwarded> |
| fresh | 2.0.0 | MIT | <https://github.com/jshttp/fresh> |
| fs-extra | 10.1.0 | MIT | <https://github.com/jprichardson/node-fs-extra> |
| function-bind | 1.1.2 | MIT | <https://github.com/Raynos/function-bind> |
| get-intrinsic | 1.3.0 | MIT | <https://github.com/ljharb/get-intrinsic> |
| get-proto | 1.0.1 | MIT | <https://github.com/ljharb/get-proto> |
| gopd | 1.2.0 | MIT | <https://github.com/ljharb/gopd> |
| graceful-fs | 4.2.11 | ISC | <https://github.com/isaacs/node-graceful-fs> |
| has-flag | 4.0.0 | MIT | <https://github.com/sindresorhus/has-flag> |
| has-symbols | 1.1.0 | MIT | <https://github.com/inspect-js/has-symbols> |
| hasown | 2.0.4 | MIT | <https://github.com/inspect-js/hasOwn> |
| heic-to | 1.6.7 | LGPL-3.0 | <https://github.com/hoppergee/heic-to> |
| http-errors | 2.0.1 | MIT | <https://github.com/jshttp/http-errors> |
| iconv-lite | 0.7.3 | MIT | <https://github.com/pillarjs/iconv-lite> |
| inherits | 2.0.4 | ISC | <https://github.com/isaacs/inherits> |
| ipaddr.js | 1.9.1 | MIT | <https://github.com/whitequark/ipaddr.js> |
| is-promise | 4.0.0 | MIT | <https://github.com/then/is-promise> |
| js-yaml | 4.3.2 | MIT | <https://github.com/nodeca/js-yaml> |
| jsonfile | 6.2.1 | MIT | <https://github.com/jprichardson/node-jsonfile> |
| lazy-val | 1.0.5 | MIT | <https://github.com/develar/lazy-val> |
| linkifyjs | 4.3.3 | MIT | <https://github.com/nfrasser/linkifyjs> |
| lodash.escaperegexp | 4.1.2 | MIT | <https://github.com/lodash/lodash> |
| lodash.isequal | 4.5.0 | MIT | <https://github.com/lodash/lodash> |
| lucide-react | 1.73.0 | ISC | <https://github.com/lucide-icons/lucide> |
| marked | 16.4.2 | MIT | <https://github.com/markedjs/marked> |
| math-intrinsics | 1.1.0 | MIT | <https://github.com/es-shims/math-intrinsics> |
| media-typer | 1.1.1 | MIT | <https://github.com/jshttp/media-typer> |
| merge-descriptors | 2.0.0 | MIT | <https://github.com/sindresorhus/merge-descriptors> |
| mime-db | 1.54.0 | MIT | <https://github.com/jshttp/mime-db> |
| mime-types | 3.0.2 | MIT | <https://github.com/jshttp/mime-types> |
| ms | 2.1.3 | MIT | <https://github.com/vercel/ms> |
| negotiator | 1.1.0 | MIT | <https://github.com/jshttp/negotiator> |
| node-addon-api | 7.1.1 | MIT | <https://github.com/nodejs/node-addon-api> |
| node-pty | 1.1.0 | MIT | <https://github.com/microsoft/node-pty> |
| object-inspect | 1.14.0 | MIT | <https://github.com/inspect-js/object-inspect> |
| on-finished | 2.4.2 | MIT | <https://github.com/jshttp/on-finished> |
| once | 1.4.0 | ISC | <https://github.com/isaacs/once> |
| orderedmap | 2.1.1 | MIT | <https://github.com/marijnh/orderedmap> |
| parseurl | 1.3.3 | MIT | <https://github.com/pillarjs/parseurl> |
| path-to-regexp | 8.4.2 | MIT | <https://github.com/pillarjs/path-to-regexp> |
| pdfjs-dist | 6.5.438 | Apache-2.0 | <https://github.com/mozilla/pdf.js> |
| prosemirror-changeset | 2.4.4 | MIT | <https://code.haverbeke.berlin/prosemirror/prosemirror-changeset> |
| prosemirror-commands | 1.7.2 | MIT | <https://code.haverbeke.berlin/prosemirror/prosemirror-commands> |
| prosemirror-dropcursor | 1.8.4 | MIT | <https://code.haverbeke.berlin/prosemirror/prosemirror-dropcursor> |
| prosemirror-gapcursor | 1.4.1 | MIT | <https://github.com/prosemirror/prosemirror-gapcursor> |
| prosemirror-history | 1.5.1 | MIT | <https://code.haverbeke.berlin/prosemirror/prosemirror-history> |
| prosemirror-inputrules | 1.5.1 | MIT | <https://github.com/prosemirror/prosemirror-inputrules> |
| prosemirror-keymap | 1.2.3 | MIT | <https://github.com/prosemirror/prosemirror-keymap> |
| prosemirror-model | 1.25.12 | MIT | <https://code.haverbeke.berlin/prosemirror/prosemirror-model> |
| prosemirror-schema-list | 1.5.1 | MIT | <https://github.com/prosemirror/prosemirror-schema-list> |
| prosemirror-state | 1.4.4 | MIT | <https://github.com/prosemirror/prosemirror-state> |
| prosemirror-tables | 1.8.5 | MIT | <https://github.com/ProseMirror/prosemirror-tables> |
| prosemirror-transform | 1.12.2 | MIT | <https://code.haverbeke.berlin/prosemirror/prosemirror-transform> |
| prosemirror-view | 1.42.6 | MIT | <https://code.haverbeke.berlin/prosemirror/prosemirror-view> |
| proxy-addr | 2.0.8 | MIT | <https://github.com/jshttp/proxy-addr> |
| qs | 6.17.1 | BSD-3-Clause | <https://github.com/ljharb/qs> |
| range-parser | 1.3.0 | MIT | <https://github.com/jshttp/range-parser> |
| raw-body | 3.0.2 | MIT | <https://github.com/stream-utils/raw-body> |
| react | 19.3.0 | MIT | <https://github.com/react/react> |
| react-compiler-runtime | 1.0.0 | MIT | <https://github.com/facebook/react> |
| react-dom | 19.3.0 | MIT | <https://github.com/react/react> |
| rope-sequence | 1.3.4 | MIT | <https://github.com/marijnh/rope-sequence> |
| router | 2.3.0 | MIT | <https://github.com/pillarjs/router> |
| safer-buffer | 2.1.2 | MIT | <https://github.com/ChALkeR/safer-buffer> |
| sax | 1.6.1 | BlueOak-1.0.0 | <https://github.com/isaacs/sax-js> |
| scheduler | 0.28.0 | MIT | <https://github.com/react/react> |
| semver | 7.7.4 | ISC | <https://github.com/npm/node-semver> |
| send | 1.2.1 | MIT | <https://github.com/pillarjs/send> |
| serve-static | 2.2.1 | MIT | <https://github.com/expressjs/serve-static> |
| setprototypeof | 1.2.0 | ISC | <https://github.com/wesleytodd/setprototypeof> |
| side-channel | 1.1.1 | MIT | <https://github.com/ljharb/side-channel> |
| side-channel-list | 1.0.1 | MIT | <https://github.com/ljharb/side-channel-list> |
| side-channel-map | 1.0.1 | MIT | <https://github.com/ljharb/side-channel-map> |
| side-channel-weakmap | 1.0.2 | MIT | <https://github.com/ljharb/side-channel-weakmap> |
| statuses | 2.0.2 | MIT | <https://github.com/jshttp/statuses> |
| style-mod | 4.1.5 | MIT | <https://code.haverbeke.berlin/marijn/style-mod> |
| supports-color | 7.2.0 | MIT | <https://github.com/chalk/supports-color> |
| thinking-orbs | 0.3.2 | MIT | <https://github.com/Jakubantalik/Libraries.dev> |
| tiny-typed-emitter | 2.1.0 | MIT | <https://github.com/binier/tiny-typed-emitter> |
| toidentifier | 1.0.1 | MIT | <https://github.com/component/toidentifier> |
| type-is | 2.1.0 | MIT | <https://github.com/jshttp/type-is> |
| undici-types | 7.24.6 | MIT | <https://github.com/nodejs/undici> |
| universalify | 2.0.1 | MIT | <https://github.com/RyanZim/universalify> |
| unpipe | 1.0.0 | MIT | <https://github.com/stream-utils/unpipe> |
| use-sync-external-store | 1.7.0 | MIT | <https://github.com/react/react> |
| vary | 1.1.2 | MIT | <https://github.com/jshttp/vary> |
| w3c-keyname | 2.2.8 | MIT | <https://github.com/marijnh/w3c-keyname> |
| wrappy | 1.0.2 | ISC | <https://github.com/npm/wrappy> |
| zustand | 5.1.0 | MIT | <https://github.com/pmndrs/zustand> |

### Bundled from devDependencies (4)

| Package | Version | License | Source |
| --- | --- | --- | --- |
| convex | 1.46.0 | Apache-2.0 | <https://github.com/get-convex/convex-backend> |
| react | 19.3.0 | MIT | <https://github.com/react/react> |
| react-dom | 19.3.0 | MIT | <https://github.com/react/react> |
| scheduler | 0.28.0 | MIT | <https://github.com/react/react> |

### Shipped in resources/backend (21)

| Package | Version | License | Source |
| --- | --- | --- | --- |
| @auth/core | 0.41.3 | ISC | <https://github.com/nextauthjs/next-auth> |
| @convex-dev/auth | 0.0.98 | Apache-2.0 | <https://github.com/convex/convex-auth> |
| @oslojs/asn1 | 1.0.0 | MIT | <https://github.com/oslo-project/asn1> |
| @oslojs/binary | 1.0.0 | MIT | <https://github.com/oslo-project/binary> |
| @oslojs/crypto | 1.0.1 | MIT | <https://github.com/oslo-project/crypto> |
| @oslojs/encoding | 1.1.0 | MIT | <https://github.com/oslo-project/encoding> |
| @panva/hkdf | 1.2.1 | MIT | <https://github.com/panva/hkdf> |
| convex | 1.46.0 | Apache-2.0 | <https://github.com/get-convex/convex-backend> |
| cookie | 1.1.1 | MIT | <https://github.com/jshttp/cookie> |
| esbuild | 0.27.0 | MIT | <https://github.com/evanw/esbuild> |
| is-network-error | 1.3.2 | MIT | <https://github.com/sindresorhus/is-network-error> |
| jose | 5.10.0 | MIT | <https://github.com/panva/jose> |
| jwt-decode | 4.0.0 | MIT | <https://github.com/auth0/jwt-decode> |
| lucia | 3.2.2 | MIT | <https://github.com/pilcrowOnPaper/lucia> |
| oauth4webapi | 3.8.8 | MIT | <https://github.com/panva/oauth4webapi> |
| path-to-regexp | 6.3.0 | MIT | <https://github.com/pillarjs/path-to-regexp> |
| preact | 10.24.3 | MIT | <https://github.com/preactjs/preact> |
| preact-render-to-string | 6.5.11 | MIT | <https://github.com/preactjs/preact-render-to-string> |
| prettier | 3.9.9 | MIT | <https://github.com/prettier/prettier> |
| server-only | 0.0.1 | MIT | <https://reactjs.org/> |
| ws | 8.21.0 | MIT | <https://github.com/websockets/ws> |

<!-- notices:end -->
