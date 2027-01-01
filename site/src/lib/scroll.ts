import { gsap } from "gsap";
import { ScrollTrigger } from "gsap/ScrollTrigger";
import Lenis from "lenis";
import { all, reducedMotion, required } from "./dom";

gsap.registerPlugin(ScrollTrigger);

export function setupScrolling() {
  gsap.to(".progress", { scaleX: 1, ease: "none", scrollTrigger: { start: 0, end: "max", scrub: true } });
  if (reducedMotion) return;

  const lenis = new Lenis({ anchors: true });
  lenis.on("scroll", ScrollTrigger.update);
  gsap.ticker.add((time) => lenis.raf(time * 1000));
  gsap.ticker.lagSmoothing(0);

  for (const row of all(".marquee-row")) {
    const direction = Number(row.dataset.direction);
    const text = required("span", row);
    row.append(text.cloneNode(true), text.cloneNode(true));
    gsap.fromTo(
      row,
      { xPercent: direction < 0 ? 0 : -40 },
      { xPercent: direction < 0 ? -40 : 0, ease: "none", scrollTrigger: { trigger: ".marquee", scrub: 0.6 } },
    );
  }

  for (const element of all(".reveal")) {
    gsap.from(element, {
      y: 60,
      autoAlpha: 0,
      duration: 1,
      ease: "expo.out",
      scrollTrigger: { trigger: element, start: "top 88%" },
    });
  }

  gsap.from(".download-title", {
    scale: 0.55,
    autoAlpha: 0,
    ease: "none",
    scrollTrigger: { trigger: ".download", start: "top bottom", end: "center center", scrub: 0.5 },
  });

  for (const button of all(".magnetic")) {
    const moveX = gsap.quickTo(button, "x", { duration: 0.4, ease: "power3.out" });
    const moveY = gsap.quickTo(button, "y", { duration: 0.4, ease: "power3.out" });
    button.addEventListener("pointermove", (event) => {
      const box = button.getBoundingClientRect();
      moveX((event.clientX - box.left - box.width / 2) * 0.25);
      moveY((event.clientY - box.top - box.height / 2) * 0.35);
    });
    button.addEventListener("pointerleave", () => {
      moveX(0);
      moveY(0);
    });
  }
}
