export type Action = "accept" | "word" | "cycle" | "dismiss";

export type Request =
  | { type: "load"; url: string }
  | { type: "text"; value: string; revision: number }
  | { type: "action"; action: Action; revision: number };

export type Response =
  | { type: "progress"; ratio: number }
  | { type: "failed" }
  | { type: "ready" }
  | {
      type: "state";
      revision: number;
      text: string;
      suggestion: string;
      correction: boolean;
      accepted: number;
    };
