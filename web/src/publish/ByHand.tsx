import { type SubmitEvent, useId } from "react";
import { Copyable } from "../Copyable";
import { MANUAL_NETWORKS } from "../channels/manual";
import type { NamedChannel } from "../channels/useChannels";
import { Picture } from "../drafts/Thumbnail";
import { useMedia } from "../drafts/useMedia";
import { type Content, db } from "../sync/db";
import { inOrder, resolveDelivery, unschedule } from "../sync/mutations";
import { useAction } from "../useAction";
import type { MediaById } from "./content";
import { focusAround } from "./focus";
import { type FileToPost, HandOver, ShareFiles } from "./HandOver";
import type { Progress } from "./progress";
import { useFiles } from "./usePublishing";

/** It is time for a post that the user publishes by hand. Everything for that is here, and they say when it is done. */
export function ByHand(props: { id: string; progress: Progress; channel: NamedChannel }) {
  const { id, progress, channel } = props;
  const { segments, settings } = progress.content;
  const { type: kind, firstComment } = settings;
  const network = MANUAL_NETWORKS.find(({ id }) => id === channel.platform);
  // Another device can have taken one out of the draft since.
  const media = useFiles(segments.flatMap(({ media }) => media).map(({ id }) => id));
  const hasComment = typeof firstComment === "string";
  const parts = segments.map(({ id, text, media: files }, index) => {
    // The names of the files count through the whole thread.
    const before = segments.slice(0, index).flatMap(({ media }) => media).length;
    const named = files.map((file, index) => fileToPost(file, before + index + 1, media));
    return { id, text, files: named };
  });
  const [first] = parts;
  return (
    <div className="by-hand">
      <p>
        Publish this on {channel.platformName}
        {typeof kind === "string" && ` as a ${kind}`}, and then say here that it is there.
      </p>
      {network && first && (
        <HandOver {...{ network, hasComment }} {...first} replies={parts.length - 1} />
      )}
      {parts.map((part, index) => (
        <Part
          key={part.id}
          {...part}
          title={parts.length > 1 ? `Post ${index + 1} of ${parts.length}` : ""}
          isFirst={index === 0}
        />
      ))}
      {hasComment && (
        <div className="outgoing">
          <strong>First comment</strong>
          <Copyable label="First comment" text={firstComment} />
        </div>
      )}
      <Answer {...{ id, progress }} />
    </div>
  );
}

type NumberedFile = FileToPost & { number: number };

function fileToPost(
  { id, alt_text }: Content["segments"][number]["media"][number],
  number: number,
  media: MediaById,
): NumberedFile {
  const mime = media.get(id)?.mime ?? "";
  const [, type = ""] = mime.split("/");
  const ending = { jpeg: "jpg", quicktime: "mov" }[type] ?? type;
  const name = ending ? `piggy-${number}.${ending}` : `piggy-${number}`;
  return { id, alt_text, mime, number, name };
}

function Part(props: { text: string; files: NumberedFile[]; title: string; isFirst: boolean }) {
  const { text, files, title, isFirst } = props;
  return (
    <div className="outgoing">
      {title && <strong>{title}</strong>}
      {text.trim() && <Copyable label={title ? `Text of ${title}` : "Text"} text={text} />}
      {files.map((file) => (
        <FileToSave key={file.id} {...file} />
      ))}
      {!isFirst && files.length > 0 && <ShareFiles files={files} />}
    </div>
  );
}

function FileToSave({ id, name, number, alt_text }: NumberedFile) {
  const { url, isVideo } = useMedia(id);
  const title = `${isVideo ? "video" : "image"} ${number}`;
  return (
    <>
      <div className="actions">
        {url ? (
          <>
            <Picture url={url} isVideo={isVideo} alt="" />
            <a className="button secondary" href={url} download={name}>
              Download {title}
            </a>
          </>
        ) : (
          <span className="muted">
            This file is not on this device yet. It appears when Piggy can be reached.
          </span>
        )}
      </div>
      {alt_text && (
        <>
          <span className="muted">Alt text of {title}</span>
          <Copyable label={`Alt text of ${title}`} text={alt_text} />
        </>
      )}
    </>
  );
}

function Answer({ id, progress }: { id: string; progress: Progress }) {
  const fieldId = useId();
  const { error, run } = useAction();

  function save(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = event.currentTarget;
    const link = String(new FormData(form).get("link")).trim();
    focusAround(form);
    run(() => inOrder(() => resolveDelivery(db, id, progress, true, link)));
  }

  return (
    <form onSubmit={save}>
      <div className="field">
        <label htmlFor={fieldId}>Link to the post (optional)</label>
        <input
          id={fieldId}
          name="link"
          type="url"
          // A link such as `javascript:` is a URL, too. The server refuses it.
          pattern="https?://.+"
          title="It starts with https://"
          placeholder="https://"
          autoComplete="off"
        />
      </div>
      <p role="alert" className="error">
        {error}
      </p>
      <div className="actions">
        <button type="submit" className="button secondary">
          Mark as posted
        </button>
        <button
          type="button"
          className="button secondary"
          onClick={({ currentTarget }) => {
            focusAround(currentTarget);
            run(() => inOrder(() => unschedule(db, id, [progress])));
          }}
        >
          Do not post it now
        </button>
      </div>
    </form>
  );
}
