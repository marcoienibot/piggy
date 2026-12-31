import { Thumbnail } from "../drafts/Thumbnail";
import type { Content } from "../sync/db";

/** Texts and files that cannot be edited here. */
export function Texts(props: {
  name: string;
  title?: string;
  note?: string;
  /** What the network shows above the text. */
  headline?: string;
  segments: Content["segments"];
}) {
  const { name, title, note, headline, segments } = props;
  return (
    <section className="panel" aria-label={name}>
      {title && <h2>{title}</h2>}
      {note && <p className="muted">{note}</p>}
      {headline && <h3 dir="auto">{headline}</h3>}
      {segments.map(({ id, text, media }) => (
        <div key={id} className="outgoing">
          <p dir="auto">{text}</p>
          {media.length > 0 && (
            <ul className="chips">
              {media.map(({ id, alt_text }) => (
                <li key={id}>
                  {/* The text is below it, also on a device that does not have the image. */}
                  <Thumbnail id={id} alt="" />
                  {alt_text && (
                    <span className="muted" dir="auto">
                      {alt_text}
                    </span>
                  )}
                </li>
              ))}
            </ul>
          )}
        </div>
      ))}
    </section>
  );
}

/** To compare what people see. The ids of the texts are not for them. */
export function lookOf(segments: Content["segments"]) {
  return JSON.stringify(
    segments.map(({ text, media }) => [text, media.map(({ id, alt_text }) => [id, alt_text])]),
  );
}
