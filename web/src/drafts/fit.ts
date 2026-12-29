/** How a text fits into the tightest limit that it has to meet. */
export interface Fit {
  used: number;
  limit: number;
  /** Where the text gets too long, as an offset into the string. */
  overflowAt?: number;
  /** The platform with that limit. */
  name: string;
}
