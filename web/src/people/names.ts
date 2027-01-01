import type { Written } from "../rules/useRules";

/** Somebody in the address book, as a text names them. The same as in `crates/rules`, which not everybody can ask. */
export const NAME = /@\{[\p{Alphabetic}\p{N}](?:[^{}=\p{Cc}]{0,98}[^{}=\p{Cc}\p{White_Space}])?\}/u;

/** How a text names somebody. */
export function inText(name: string) {
  return `@{${name}}`;
}

/** Whether both are the same name. */
export function isSameName(name: string, other: string) {
  return name.toLowerCase() === other.toLowerCase();
}

/**
 * The start of a name before the cursor. After one of these letters, it is a part of an email address, for example. Chinese
 * and Japanese have no spaces, so it can come after any other. A name can have an `@` itself, but only the brackets say so.
 */
const STARTED = /(?<![\p{Script=Latin}\d_])@(?:\{([^{}=\n]*)|([^@{}=\n]*))$/u;
/** Whether a text ends in a link, such as the one of a profile. It looks for the end first, because that is quick. */
const ENDS_IN_LINK = /$(?<=(?::\/\/|\.[a-z]{2,}\/)[!-~]*)/i;

/** The name that the user is writing at the cursor: what they have of it, and the part of the text that it takes. */
export function startedName(text: string, cursor: number) {
  const match = STARTED.exec(text.slice(0, cursor));
  if (!match || ENDS_IN_LINK.test(text.slice(0, match.index))) {
    return null;
  }
  const [, inBrackets, typed = inBrackets ?? ""] = match;
  const start = match.index;
  const [whole = ""] = /^@\{[^{}=\p{Cc}]*\}/u.exec(text.slice(start)) ?? [];
  const end = start + whole.length;
  // The user can have deleted a part of the name. But the bracket can also be the end of something else, such as code.
  const isName = cursor === end - 1 || NAME.test(whole.replace(/^@\{\s+/, "@{"));
  return { typed, start, end: isName ? end : cursor };
}

/** Where a place in the text of a network is in the text of the user. */
export function placeIn({ people }: Written, at: number): number {
  let shift = 0;
  for (const mention of people) {
    const start = mention.at + shift;
    if (at <= start) {
      break;
    }
    if (at < start + mention.text.length) {
      return mention.at;
    }
    shift += mention.text.length - mention.length;
  }
  return at - shift;
}
