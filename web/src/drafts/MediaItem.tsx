import { useId, useMemo } from "react";
import { AltTextAi } from "../ai/AltTextAi";
import { type Copy, db } from "../sync/db";
import { saveAltText } from "../sync/mutations";
import { CopyNotice } from "./CopyNotice";
import { GrowingTextarea } from "./GrowingTextarea";
import { MAX_TEXT } from "./limits";
import { useEdited } from "./useEdited";
import { useMedia } from "./useMedia";

export function MediaItem(props: {
  id: string;
  post: string;
  copies: Copy[];
  onRemove: () => void;
  onDropCopy: (id: string) => void;
}) {
  const { row, media, url, isVideo, isUploaded, isMissing } = useMedia(props.id);
  if (!row || !media) {
    return null;
  }
  const kind = isVideo ? "video" : "image";
  return (
    <li className="media-item" data-media={props.id}>
      <div className="media-frame">
        {isMissing && (
          <p className="muted">
            This image is not on this device yet. It appears when Piggy can be reached.
          </p>
        )}
        {url && isVideo && (
          // biome-ignore lint/a11y/useMediaCaption: it is the user's own file, before it is published
          <video src={url} controls playsInline preload="metadata" />
        )}
        {url && !isVideo && <img src={url} alt={media.alt_text} />}
      </div>
      <div className="media-details">
        {!isVideo && (
          <>
            <AltText {...props} key={props.id} text={media.alt_text} version={row.version} />
            <AltTextAi
              id={props.id}
              media={media}
              version={row.version}
              isSynced={isUploaded && !row.local}
            />
          </>
        )}
        <div className="actions">
          <button type="button" className="button secondary" onClick={props.onRemove}>
            Remove {kind}
          </button>
          {!isUploaded && <span className="muted">Waiting to be uploaded</span>}
        </div>
      </div>
    </li>
  );
}

function AltText(props: {
  id: string;
  post: string;
  text: string;
  version: number;
  copies: Copy[];
  onDropCopy: (id: string) => void;
}) {
  const { id, post, text, version } = props;
  const stored = useMemo(() => ({ value: text, version }), [text, version]);
  const { value, edit } = useEdited(stored, (from, to, dropCopies: string[] = []) =>
    saveAltText(db, id, post, from, to, dropCopies),
  );
  const fieldId = useId();

  return (
    <>
      <div className="field">
        <label htmlFor={fieldId}>Alt text</label>
        <GrowingTextarea
          id={fieldId}
          value={value}
          onChange={(text) => edit(() => text)}
          maxLength={MAX_TEXT}
          placeholder="Describe the image for people who cannot see it"
        />
      </div>
      {props.copies.map((copy) => (
        <CopyNotice
          key={copy.id}
          text={copy.text}
          onUse={() => edit(() => copy.text, [copy.id])}
          onDiscard={() => props.onDropCopy(copy.id)}
        />
      ))}
    </>
  );
}
