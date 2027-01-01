import { required, reducedMotion, whileVisible } from "../lib/dom";

const words = ["hello", "password", "invoice", "meeting", "love", "budget", "doctor", "family", "secret", "address", "tomorrow", "mom", "plan", "morning"];

export function setupPrivacy() {
  const canvas = required<HTMLCanvasElement>(".privacy-canvas");
  const context = canvas.getContext("2d")!;
  let width = 0;
  let height = 0;

  const particles = words.flatMap((word) =>
    [0, 1].map(() => ({
      word,
      x: Math.random(),
      y: Math.random(),
      speedX: (Math.random() - 0.5) * 0.0012,
      speedY: (Math.random() - 0.5) * 0.0012,
      flash: 0,
    })),
  );

  const draw = () => {
    context.clearRect(0, 0, width, height);
    const inset = 24;
    context.strokeStyle = "rgba(56,189,248,0.35)";
    context.lineWidth = 1.5;
    context.beginPath();
    context.roundRect(inset, inset, width - inset * 2, height - inset * 2, 28);
    context.stroke();
    context.font = "400 14px 'JetBrains Mono Variable', monospace";
    for (const particle of particles) {
      particle.x += particle.speedX;
      particle.y += particle.speedY;
      if (particle.x < 0 || particle.x > 1) {
        particle.speedX *= -1;
        particle.flash = 1;
      }
      if (particle.y < 0 || particle.y > 1) {
        particle.speedY *= -1;
        particle.flash = 1;
      }
      particle.x = Math.min(1, Math.max(0, particle.x));
      particle.y = Math.min(1, Math.max(0, particle.y));
      particle.flash *= 0.96;
      const textWidth = context.measureText(particle.word).width;
      const x = inset + 14 + particle.x * (width - inset * 2 - 28 - textWidth);
      const y = inset + 24 + particle.y * (height - inset * 2 - 36);
      context.fillStyle = `rgba(${148 - particle.flash * 92},${163 + particle.flash * 26},${184 + particle.flash * 64},${0.22 + particle.flash * 0.7})`;
      context.fillText(particle.word, x, y);
    }
  };

  new ResizeObserver(() => {
    const ratio = Math.min(window.devicePixelRatio, 2);
    width = canvas.clientWidth;
    height = canvas.clientHeight;
    canvas.width = width * ratio;
    canvas.height = height * ratio;
    context.setTransform(ratio, 0, 0, ratio, 0, 0);
    draw();
  }).observe(canvas);

  if (reducedMotion) return;

  whileVisible(canvas, () => {
    let frame = 0;
    const loop = () => {
      draw();
      frame = requestAnimationFrame(loop);
    };
    frame = requestAnimationFrame(loop);
    return () => cancelAnimationFrame(frame);
  });
}
