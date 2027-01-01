import { gsap } from "gsap";
import { all, reducedMotion, required, wait, whileVisible } from "../lib/dom";

export function setupApps() {
  all(".window[data-typed]").forEach((card, order) => {
    const body = required(".window-body", card);
    const typed = document.createElement("span");
    const caret = document.createElement("span");
    const ghost = document.createElement("span");
    const line = document.createElement("p");
    caret.className = "caret";
    ghost.className = "ghost";
    line.append(typed, caret, ghost);
    body.append(line);
    const text = card.dataset.typed ?? "";
    const completion = card.dataset.ghost ?? "";

    if (reducedMotion) {
      typed.textContent = text;
      ghost.textContent = completion;
      return;
    }

    let run = 0;
    whileVisible(card, () => {
      const current = ++run;
      const play = async () => {
        await wait(order * 250);
        while (current === run) {
          ghost.textContent = "";
          ghost.classList.remove("accepted");
          for (let length = 0; length <= text.length && current === run; length++) {
            typed.textContent = text.slice(0, length);
            await wait(55);
          }
          ghost.textContent = completion;
          await wait(900);
          ghost.classList.add("accepted");
          gsap.fromTo(card, { "--flash": 1 }, { "--flash": 0, duration: 0.8 });
          await wait(1800);
        }
      };
      void play();
      return () => {
        run++;
      };
    });
  });

  if (reducedMotion) return;

  gsap.matchMedia().add("(min-width: 900px)", () => {
    const track = required(".apps-track");
    const distance = () => Math.max(0, track.scrollWidth - document.documentElement.clientWidth);
    const slide = gsap.to(track, {
      x: () => -distance(),
      ease: "none",
      scrollTrigger: { trigger: ".apps", start: "top top", end: () => `+=${distance() * 1.2}`, pin: true, scrub: 0.5, invalidateOnRefresh: true },
    });
    for (const card of all(".window")) {
      gsap.fromTo(
        card,
        { rotateY: -24, rotateZ: 2, scale: 0.86 },
        { rotateY: 0, rotateZ: 0, scale: 1, ease: "none", scrollTrigger: { trigger: card, containerAnimation: slide, start: "left right", end: "center 55%", scrub: true } },
      );
    }
  });
}
