import "@fontsource-variable/inter";
import "./promo.css";
import { gsap } from "gsap";
import { SplitText } from "gsap/SplitText";
import { all, required } from "../lib/dom";

gsap.registerPlugin(SplitText);

declare global {
  interface Window {
    promo: { duration: number; seek(seconds: number): void };
  }
}

const typed = required(".editor .typed");
const ghost = required(".editor .ghost");
const caret = required(".editor .caret");
const counter = required(".count strong");
const glow = required(".glow");

const keystrokes = [
  { at: 5.0, until: 6.3, before: "", text: "Thank you for your em", completion: "ail", acceptAt: 7.1, saved: 2 },
  { at: 7.6, until: 8.7, before: "Thank you for your email", text: ". I am looking forw", completion: "ard to", acceptAt: 9.5, saved: 7 },
];

function renderEditor(time: number) {
  let line = "";
  let suggestion = "";
  let saved = 0;
  for (const step of keystrokes) {
    if (time < step.at) continue;
    const progress = Math.min((time - step.at) / (step.until - step.at), 1);
    const accepted = time >= step.acceptAt;
    line = step.before + step.text.slice(0, Math.round(progress * step.text.length)) + (accepted ? step.completion : "");
    suggestion = !accepted && progress === 1 ? step.completion : "";
    if (accepted) saved = step.saved;
  }
  typed.textContent = line;
  ghost.textContent = suggestion;
  counter.textContent = String(saved);
}

document.fonts.ready.then(() => {
  const timeline = gsap.timeline({ paused: true, defaults: { ease: "expo.out", duration: 0.8 } });
  const show = (scene: string, at: number) => timeline.set(scene, { visibility: "visible" }, at);
  const hide = (scene: string, at: number) =>
    timeline
      .to(scene, { autoAlpha: 0, scale: 1.25, filter: "blur(14px)", duration: 0.45, ease: "power3.in" }, at - 0.45)
      .set(scene, { visibility: "hidden" }, at);

  show(".intro", 0);
  timeline
    .from(glow, { scale: 0, duration: 1.6 }, 0)
    .from(".intro .tile", { scale: 0, rotation: -40, duration: 1.2, ease: "back.out(1.6)" }, 0.2)
    .from(".intro .tile i", { scaleY: 0 }, 0.9)
    .to(".intro .tile", { width: "90vw", height: "46rem", borderRadius: "4rem", duration: 0.9, ease: "expo.inOut" }, 2.4)
    .to(".intro .tile > *", { autoAlpha: 0, duration: 0.3 }, 2.4)
    .set(".intro", { visibility: "hidden" }, 3.3);

  show(".editor", 3.3);
  timeline
    .from(".editor .card", { rotationX: 25, y: 60, transformPerspective: 1200 }, 3.3)
    .from(".editor .key, .editor .count", { y: 300, autoAlpha: 0, stagger: 0.1 }, 4.1);
  for (const { acceptAt } of keystrokes) {
    timeline
      .to(".editor .key", { y: 18, scale: 0.9, "--flash": 1, duration: 0.1, ease: "power2.in" }, acceptAt - 0.1)
      .to(".editor .key", { y: 0, scale: 1, "--flash": 0, duration: 0.5, ease: "back.out(3)" }, acceptAt)
      .fromTo(counter, { scale: 2 }, { scale: 1, duration: 0.5, ease: "back.out(2)", immediateRender: false }, acceptAt);
  }
  hide(".editor", 10.4);

  show(".apps", 10.4);
  timeline
    .from(".app", { z: -900, rotationY: (index) => (index % 2 ? -70 : 70), y: (index) => (index < 2 ? -200 : 200), autoAlpha: 0, stagger: 0.18, duration: 1 }, 10.4)
    .from(".apps h2", { y: 80, autoAlpha: 0 }, 11.4)
    .fromTo(".app em", { color: "#64748b" }, { color: "#f8fafc", stagger: 0.35, duration: 0.25 }, 12.2);
  hide(".apps", 14.6);

  show(".words", 14.6);
  const first = new SplitText(".words .first", { type: "chars, words" });
  const second = new SplitText(".words .second", { type: "chars, words" });
  timeline
    .from(first.chars, { yPercent: 140, rotationX: -90, autoAlpha: 0, stagger: 0.04 }, 14.6)
    .from(second.chars, { autoAlpha: 0, filter: "blur(12px)", stagger: 0.03 }, 15.6)
    .to(second.chars, { color: "#f8fafc", stagger: 0.025, duration: 0.2 }, 17)
    .fromTo(glow, { scale: 1 }, { scale: 1.5, duration: 0.25, yoyo: true, repeat: 1, ease: "power2.out", immediateRender: false }, 17);
  hide(".words", 18.6);

  show(".private", 18.6);
  timeline
    .from(".ring", { scale: 3, autoAlpha: 0, duration: 1.1 }, 18.6)
    .from(".private h2", { y: 70, autoAlpha: 0 }, 18.9)
    .to(".ring", { scale: 0.2, autoAlpha: 0, duration: 0.6, ease: "expo.in" }, 20.9);
  hide(".private", 21.5);

  show(".outro", 21.5);
  timeline
    .from(".outro .tile", { scale: 0, rotation: 30, duration: 1.1, ease: "back.out(1.7)" }, 21.5)
    .from(all(".outro h2, .outro p, .outro small"), { y: 60, autoAlpha: 0, stagger: 0.18 }, 22)
    .to({}, { duration: 0.1 }, 24.9);

  const seek = (seconds: number) => {
    timeline.time(seconds);
    renderEditor(seconds);
    caret.style.opacity = Math.floor(seconds * 2.4) % 2 ? "0.15" : "1";
    gsap.set(glow, { xPercent: Math.sin(seconds * 0.5) * 12, yPercent: Math.cos(seconds * 0.4) * 10 });
  };

  window.promo = { duration: timeline.duration(), seek };
  seek(0);
  if (!new URLSearchParams(location.search).has("render")) {
    gsap.ticker.add((time) => seek(time % timeline.duration()));
  }
});
