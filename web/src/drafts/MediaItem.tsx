import { useId, useMemo, useRef, useState } from "react";
import { AltTextAi } from "../ai/AltTextAi";
import { Icon } from "../Icon";
import { useNotify } from "../Notice";
import { useOffline } from "../offline";
import { type Copy, db } from "../sync/db";
import { inOrder, restoreCopyOfAltText, saveAltText } from "../sync/mutations";
import { CopyNotice } from "./CopyNotice";
import { changeField } from "./changeField";
import { focusOnPart } from "./focus";
import { GrowingTextarea } from "./GrowingTextarea";
import { MAX_TEXT } from "./limits";
import { useEdited } from "./useEdited";
import { useMedia } from "./useMedia";

export function MediaItem(props: {
  id: string;
  post: string;
  /** Its place among the images and videos of the post. */
  index: number;
  count: number;
  copies: Copy[];
  onRemove: (kind: string) => void;
  onMove: (by: -1 | 1) => void;
  onDropCopy: (copy: Copy) => void;
}) {
  const { row, media, url, isVideo, isUploaded, isMissing } = useMedia(props.id);
  if (!row || !media) {
    return null;
  }
  const { index, count } = props;
  const kind = isVideo ? "video" : "image";
  const name = count > 1 ? `${kind} ${index + 1}` : kind;
  return (
    <li className="media-item" data-media={props.id} tabIndex={-1}>
      <div className="media-frame">
        {isMissing && (
          <p className="muted">
            This image is not on this device yet. It appears when Piggy can be reached.
          </p>
        )}
        {url && isVideo && <Video src={url} />}
        {url && !isVideo && <img src={url} alt={media.alt_text} />}
      </div>
      <div className="media-details">
        {!isVideo && (
          <>
            <AltText
              {...props}
              key={props.id}
              label={count > 1 ? `Alt text of ${name}` : "Alt text"}
              text={media.alt_text}
              version={row.version}
            />
            <AltTextAi
              id={props.id}
              media={media}
              version={row.version}
              isSynced={isUploaded && !row.local}
            />
          </>
        )}
        <div className="actions">
          <button
            type="button"
            className="button secondary"
            onClick={() => props.onRemove(isVideo ? "Video" : "Image")}
          >
            Remove {name}
          </button>
          {count > 1 && (
            <div className="move-media">
              <button
                type="button"
                className="icon-button"
                aria-label={`Move ${name} up`}
                disabled={index === 0}
                onClick={() => props.onMove(-1)}
              >
                <Icon path="M12 19V5M6 11l6-6 6 6" />
              </button>
              <button
                type="button"
                className="icon-button"
                aria-label={`Move ${name} down`}
                disabled={index === count - 1}
                onClick={() => props.onMove(1)}
              >
                <Icon path="M12 5v14M6 13l6 6 6-6" />
              </button>
            </div>
          )}
          {!isUploaded && <span className="muted">Waiting to be uploaded</span>}
        </div>
      </div>
    </li>
  );
}

function Video({ src }: { src: string }) {
  const isOffline = useOffline();
  const [isBroken, setIsBroken] = useState(false);
  return isBroken && isOffline ? (
    <p className="muted">
      This video is only on the server. You can play it when Piggy can be reached.
    </p>
  ) : (
    // biome-ignore lint/a11y/useMediaCaption: it is the user's own file, before it is published
    <video
      src={src}
      controls
      playsInline
      preload="metadata"
      onError={() => setIsBroken(true)}
      onLoadedMetadata={() => setIsBroken(false)}
    />
  );
}

function AltText(props: {
  id: string;
  post: string;
  label: string;
  text: string;
  version: number;
  copies: Copy[];
  onDropCopy: (copy: Copy) => void;
}) {
  const { id, post, text, version } = props;
  const stored = useMemo(() => ({ value: text, version }), [text, version]);
  const { value, edit } = useEdited(stored, (from, to, dropCopies: string[] = []) =>
    saveAltText(db, id, post, from, to, dropCopies),
  );
  const fieldId = useId();
  const field = useRef<HTMLTextAreaElement>(null);
  const notify = useNotify();

  function applyCopy(copy: Copy) {
    focusOnPart(id);
    if (field.current) {
      changeField(field.current, copy.text);
    }
    edit(() => copy.text, [copy.id]);
    notify({
      text: "The other version is used now",
      draft: post,
      undo: () => inOrder(() => restoreCopyOfAltText(db, post, copy, value)),
    });
  }

  return (
    <>
      <div className="field">
        <label htmlFor={fieldId}>{props.label}</label>
        <GrowingTextarea
          ref={field}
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
          onUse={() => applyCopy(copy)}
          onDiscard={() => props.onDropCopy(copy)}
        />
      ))}
    </>
  );
}
