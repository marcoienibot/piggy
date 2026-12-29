/** How a text fits into the tightest limit that it has to meet. */
export interface Fit {
  used: number;
  limit: number;
  /** How much of the text would fit everywhere if all of it counted alike. More than 1 if it has room. */
  share: number;
  /** Where the text gets too long, as an offset into the string. */
  overflowAt?: number;
  /** The platform with that limit. */
  name: string;
}
