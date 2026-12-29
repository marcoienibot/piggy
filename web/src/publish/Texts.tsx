import { Thumbnail } from "../drafts/Thumbnail";
import type { Content } from "../sync/db";

/** Texts and files that cannot be edited here. */
export function Texts(props: {
  name: string;
  title?: string;
  note?: string;
  segments: Content["segments"];
}) {
  const { name, title, note, segments } = props;
  return (
    <section className="panel" aria-label={name}>
      {title && <h2>{title}</h2>}
      {note && <p className="muted">{note}</p>}
      {segments.map(({ id, text, media }) => (
        <div key={id} className="outgoing">
          <p>{text}</p>
          {media.length > 0 && (
            <ul className="chips">
              {media.map(({ id, alt_text }) => (
                <li key={id}>
                  <Thumbnail id={id} />
                  {alt_text && <span className="muted">{alt_text}</span>}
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
