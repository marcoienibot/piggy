/** How a text fits into the tightest limit that it has to meet. */
export interface Fit {
  used: number;
  limit: number;
  /** How much of the text would fit everywhere if all of it counted alike. More than 1 if it has room. */
  share: number;
  /** Where the text gets too long, as an offset into the string. */
  overflowAt?: number;
  /** The rules refuse it on one of the platforms. That can also be because of its bytes, which nobody counts here. */
  isTooLong: boolean;
  /** A channel that refuses it because of that, but takes a thread. */
  splitIn?: string;
  /** The platform with that limit. */
  name: string;
}
