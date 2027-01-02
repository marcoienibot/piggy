import { type SubmitEvent, useId, useRef } from "react";
import { request } from "../api";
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
import type { Progress } from "./progress";
import { useFiles } from "./usePublishing";

/** It is time for a post that the user publishes by hand. Everything for that is here, and they say when it is done. */
export function ByHand(props: { id: string; progress: Progress; channel: NamedChannel }) {
  const { id, progress, channel } = props;
  const { segments, settings } = progress.content;
  const { platform, platformName } = channel;
  const { type: kind, firstComment } = settings;
  const address = MANUAL_NETWORKS.find((network) => network.id === platform)?.address;
  const files = segments.flatMap((segment) => segment.media);
  // Another device can have taken one out of the draft since.
  const media = useFiles(files.map(({ id }) => id));
  return (
    <div className="by-hand">
      <p>
        Publish this on {platformName}
        {typeof kind === "string" && ` as a ${kind}`}, and then say here that it is there.
      </p>
      {segments.map((segment, index) => (
        <Part
          key={segment.id}
          segment={segment}
          title={segments.length > 1 ? `Post ${index + 1} of ${segments.length}` : ""}
          // The names of the files count through the whole thread.
          first={segments.slice(0, index).flatMap(({ media }) => media).length + 1}
          media={media}
        />
      ))}
      {typeof firstComment === "string" && (
        <div className="outgoing">
          <strong>First comment</strong>
          <Copyable label="First comment" text={firstComment} />
        </div>
      )}
      {address && (
        <a className="button secondary" href={address} target="_blank" rel="noreferrer">
          Open {platformName}
        </a>
      )}
      <Answer {...{ id, progress }} />
    </div>
  );
}

type Segment = Content["segments"][number];

function Part(props: { segment: Segment; title: string; first: number; media: MediaById }) {
  const { segment, title, first, media } = props;
  const { text } = segment;
  const files = segment.media.map(({ id, alt_text }, index) => {
    const mime = media.get(id)?.mime ?? "";
    return { id, alt_text, mime, number: first + index, name: nameFor(first + index, mime) };
  });
  return (
    <div className="outgoing">
      {title && <strong>{title}</strong>}
      {text.trim() && <Copyable label={title ? `Text of ${title}` : "Text"} text={text} />}
      {files.map((file) => (
        <FileToSave key={file.id} {...file} />
      ))}
      {files.length > 0 && <Share files={files} />}
    </div>
  );
}

interface NamedFile {
  id: string;
  name: string;
  mime: string;
}

/** Such as "piggy-1.jpg". */
function nameFor(number: number, mime: string) {
  const [, type = ""] = mime.split("/");
  const ending = { jpeg: "jpg", quicktime: "mov" }[type] ?? type;
  return ending ? `piggy-${number}.${ending}` : `piggy-${number}`;
}

function FileToSave(props: NamedFile & { number: number; alt_text: string }) {
  const { id, name, number, alt_text } = props;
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

/**
 * With the share sheet of the system, for example to the app of the network. Without the text, because some apps would drop
 * it. Not every browser can do this, or takes every file.
 */
function Share({ files }: { files: NamedFile[] }) {
  const { busy, error, run } = useAction();
  const loaded = useRef<File[]>(undefined);
  const empty = files.map(({ name, mime }) => new File([], name, { type: mime }));
  if (!navigator.canShare?.({ files: empty })) {
    return null;
  }

  async function share() {
    loaded.current ??= await Promise.all(files.map(load));
    try {
      await navigator.share({ files: loaded.current });
    } catch (error) {
      const name = error instanceof DOMException && error.name;
      if (name === "NotAllowedError") {
        // The browser wants a click right before this, and a big file takes longer to load.
        throw new Error("The files are ready now. Press the button once more.");
      }
      // The user has changed their mind.
      if (name !== "AbortError") {
        throw error;
      }
    }
  }

  return (
    <>
      <p role="alert" className="error">
        {error}
      </p>
      <div className="actions">
        <button type="button" className="button secondary" onClick={() => run(share)}>
          {busy ? "One moment…" : `Share ${files.length > 1 ? "files" : "file"}`}
        </button>
      </div>
    </>
  );
}

async function load({ id, name, mime }: NamedFile) {
  const stored = (await db.blobs.get(id))?.blob;
  return new File([stored ?? (await download(id))], name, { type: mime });
}

/** Videos are only on the server. */
async function download(id: string) {
  const response = await request("GET", `/api/media/${id}`, { timeout: 600_000 });
  if (!response.ok) {
    throw new Error("Piggy could not load the file.");
  }
  return response.blob();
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
        <button type="submit" className="button">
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
