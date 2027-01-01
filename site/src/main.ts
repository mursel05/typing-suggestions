import "@fontsource-variable/inter";
import "@fontsource-variable/jetbrains-mono";
import "lenis/dist/lenis.css";
import "./styles.css";
import { setupPlayground } from "./demo/playground";
import { required } from "./lib/dom";
import { setupScrolling } from "./lib/scroll";
import { setupApps } from "./scenes/apps";
import { setupHero } from "./scenes/hero";
import { setupKeys } from "./scenes/keys";
import { setupPrivacy } from "./scenes/privacy";
import { setupStory } from "./scenes/story";

setupStory();
setupApps();
setupPrivacy();
setupKeys();
setupPlayground();
setupScrolling();

let pressKeycap = () => {};
void setupHero(() => pressKeycap());

document.fonts.ready
  .then(() => import("./scenes/keycap"))
  .then(({ createKeycap }) => {
    const keycap = createKeycap(required<HTMLCanvasElement>(".hero-canvas"));
    pressKeycap = () => keycap.press();
  })
  .catch(() => required(".hero-canvas").remove());
