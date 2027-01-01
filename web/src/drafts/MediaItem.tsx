import { useId, useMemo, useRef, useState } from "react";
import { AltTextAi } from "../ai/AltTextAi";
import { useNotify } from "../Notice";
import { useOffline } from "../offline";
import { type Copy, db } from "../sync/db";
import { inOrder, restoreCopyOfAltText, saveAltText } from "../sync/mutations";
import { CopyNotice } from "./CopyNotice";
import { changeField } from "./changeField";
import { focusOnPart } from "./focus";
import { GrowingTextarea } from "./GrowingTextarea";
import { ItemButtons } from "./ItemButtons";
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
  const kind = isVideo ? "Video" : "Image";
  const title = count > 1 ? `${kind} ${index + 1}` : kind;
  const name = title.toLowerCase();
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
        <header>
          <strong>{title}</strong>
          <ItemButtons
            {...{ name, index, count }}
            onMove={props.onMove}
            onRemove={() => props.onRemove(kind)}
          />
        </header>
        {!isVideo && (
          <>
            <AltText
              {...props}
              key={props.id}
              // The title above it says which one.
              of={count > 1 ? `of ${name}` : ""}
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
        {/* Last, so that the text above it stays in its place when this goes away. */}
        {!isUploaded && <p className="muted">Waiting to be uploaded</p>}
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
  /** Which image it is about, for screen readers. */
  of: string;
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
        <label htmlFor={fieldId}>
          Alt text <span className="visually-hidden">{props.of}</span>
        </label>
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
