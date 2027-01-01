# Website

The landing page for Typing Suggestions and the promo video, built with Vite, TypeScript, GSAP, Lenis and Three.js. Fonts and libraries are bundled, so the page loads nothing from other hosts and has no analytics.

The "try it" box runs the real `engine` and `predictor` crates compiled to WebAssembly (`engine/`), in a web worker. The model downloads only when the visitor gets close to that section.

Needs Node 22+, Rust with the `wasm32-unknown-unknown` target and, for the video, ffmpeg and a Playwright Chromium.

```bash
npm ci
npm run engine
npm run dev
```

`npm run build` writes `dist/`. `npm run promo` renders the video to `dist-promo/`, in 1920x1080 and 1080x1920, without sound. `/promo.html` plays it live.

`.github/workflows/site.yml` builds the page on pull requests and publishes it to GitHub Pages from `main`.

The sample sentences on the page and in the video are real suggestions from a fresh model. Check them again if the model or the ranking changes.
