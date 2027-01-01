import { gsap } from "gsap";
import { SplitText } from "gsap/SplitText";
import { reducedMotion, required, wait, whileVisible } from "../lib/dom";

gsap.registerPlugin(SplitText);

const phrases = [
  ["Thank you for your em", "ail"],
  ["I am looking forw", "ard to"],
  ["Please let me kn", "ow"],
  ["I will be ha", "ppy"],
  ["Hope you have a great we", "ekend"],
] as const;

export async function setupHero(onAccept: () => void) {
  const typed = required(".hero-typing .typed");
  const ghost = required(".hero-typing .ghost");

  if (reducedMotion) {
    typed.textContent = phrases[0][0];
    ghost.textContent = phrases[0][1];
    return;
  }

  await document.fonts.ready;
  const headline = new SplitText(".hero h1 .line", { type: "chars, words" });
  gsap
    .timeline({ defaults: { ease: "expo.out" } })
    .from(headline.chars, { yPercent: 120, rotateX: -90, autoAlpha: 0, duration: 1.1, stagger: 0.022 })
    .from(".hero .eyebrow, .hero .lede, .hero .actions, .hero-typing", { y: 30, autoAlpha: 0, duration: 0.9, stagger: 0.1 }, "-=0.8");

  gsap.to(".hero-copy", {
    yPercent: -18,
    autoAlpha: 0,
    ease: "none",
    scrollTrigger: { trigger: ".hero", start: "top top", end: "bottom 30%", scrub: true },
  });

  let running = false;
  whileVisible(required(".hero"), () => {
    running = true;
    return () => {
      running = false;
    };
  });

  for (let index = 0; ; index = (index + 1) % phrases.length) {
    while (!running || document.hidden) await wait(300);
    const [start, rest] = phrases[index]!;
    ghost.textContent = "";
    ghost.classList.remove("accepted");
    for (let length = 1; length <= start.length; length++) {
      typed.textContent = start.slice(0, length);
      await wait(45 + Math.random() * 45);
    }
    ghost.textContent = rest;
    await wait(750);
    onAccept();
    ghost.classList.add("accepted");
    await wait(1500);
  }
}
