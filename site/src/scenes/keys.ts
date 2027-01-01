import { gsap } from "gsap";
import { all, reducedMotion } from "../lib/dom";

export function setupKeys() {
  const caps = all(".keycaps kbd");
  const setPressed = (code: string, pressed: boolean) => {
    for (const cap of caps) {
      if (cap.dataset.code?.split(" ").includes(code)) cap.classList.toggle("down", pressed);
    }
  };
  window.addEventListener("keydown", (event) => setPressed(event.code, true));
  window.addEventListener("keyup", (event) => setPressed(event.code, false));
  window.addEventListener("blur", () => caps.forEach((cap) => cap.classList.remove("down")));

  if (reducedMotion) return;

  gsap.from(".key-list li", {
    y: 120,
    rotateX: -70,
    autoAlpha: 0,
    duration: 1,
    ease: "back.out(1.6)",
    stagger: 0.12,
    scrollTrigger: { trigger: ".key-list", start: "top 85%" },
  });
}
