import type { Fit } from "../drafts/fit";

/**
 * How many characters the AI may use for this text. Platforms count in their own ways: a link can count as
 * fewer characters than it has, and a Chinese one as two. So this assumes that the rest counts like this text.
 */
export function maxCharacters(text: string, { used, limit }: Fit) {
  return Math.max(1, Math.floor((limit * [...text].length) / used));
}

/** What to say if this is the text after all edits, and it does not fit. */
export function tooLong(fit: Fit | undefined) {
  if (fit && fit.used > fit.limit) {
    const over = (fit.used - fit.limit).toLocaleString();
    return `With all edits, the text is still ${over} too long for ${fit.name}.`;
  }
}
