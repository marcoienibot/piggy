import { useLiveQuery } from "dexie-react-hooks";
import { type ReactNode, useRef, useState } from "react";
import { request } from "../api";
import { copy } from "../Copyable";
import { type ManualNetwork, pageFor } from "../channels/manual";
import { listed } from "../channels/useChannels";
import { db } from "../sync/db";
import { useAction } from "../useAction";

export interface FileToPost {
  id: string;
  /** Such as "piggy-1.jpg". */
  name: string;
  mime: string;
  alt_text: string;
}

/**
 * Brings the user as close to the finished post as one press can: to the page of the network with the text in it, or to its
 * app with the files. Says what is still to do there.
 */
export function HandOver(props: {
  network: ManualNetwork;
  /** Of the first post of a thread. */
  text: string;
  files: FileToPost[];
  /** How many posts come after it. */
  replies: number;
  hasComment: boolean;
}) {
  const { network, text, files, replies, hasComment } = props;
  const { name, filledBy } = network;
  const hasText = text.trim() !== "";
  const hasFiles = files.length > 0;
  // `false`: take it from the page.
  const [isCopied, setIsCopied] = useState(navigator.clipboard ? undefined : false);
  // A link leaves the files behind, and not every app takes the text from it.
  const isShared = (hasFiles || filledBy !== "website and app") && canShare(files, text);
  const kind = kindOf(files);
  const altTexts = files.filter(({ alt_text }) => alt_text).length;
  const missing = [
    !isShared && hasFiles && `the ${kind}`,
    altTexts > 0 && `the alt ${altTexts > 1 ? "texts" : "text"}`,
    replies > 0 && `the other ${replies > 1 ? `${replies} posts` : "post"}`,
    hasComment && "the first comment",
  ].filter((part) => part !== false);
  const hints = [
    isShared && `Choose ${name} in the list that opens.`,
    hasText && hintFor(isCopied),
    missing.length > 0 && `Also add ${listed(missing)} from below.`,
    isShared &&
      `If ${name} is not in the list, use “Open ${name}”${hasFiles ? ` and add the ${kind} yourself` : ""}.`,
  ];

  async function copyText() {
    if (hasText) {
      setIsCopied(await copy(text));
    }
  }

  const link = (
    <a
      className={isShared ? "button secondary" : "button"}
      href={pageFor(network, text)}
      target="_blank"
      rel="noreferrer"
      onClick={copyText}
    >
      Open {name}
    </a>
  );
  return (
    <>
      {isShared ? (
        <Share isMain label={`Share to ${name}`} {...{ files, text }} onPress={copyText}>
          {link}
        </Share>
      ) : (
        link
      )}
      <p role="status">{hints.filter(Boolean).join(" ")}</p>
    </>
  );
}

/** About the text. Nobody tells Piggy whether the network has taken it, or whether something else was copied since. */
function hintFor(isCopied: boolean | undefined) {
  if (isCopied === false) {
    return "If the text is missing there, take it from below.";
  }
  return `The text ${isCopied ? "was copied" : "gets copied, too"}. Paste it there if it is missing.`;
}

function kindOf(files: FileToPost[]) {
  const kinds = new Set(files.map(({ mime }) => mime.split("/")[0]));
  const kind = ["image", "video"].find((kind) => kinds.size === 1 && kinds.has(kind)) ?? "file";
  return files.length > 1 ? `${kind}s` : kind;
}

/**
 * Whether there is a share sheet for the files, or for the text if there are none. The one of a computer does not count,
 * because the networks have no apps there.
 */
function canShare(files: FileToPost[], text: string) {
  // The files themselves may not be here yet.
  const empty = files.map(({ name, mime }) => new File([], name, { type: mime }));
  return (
    matchMedia("(pointer: coarse)").matches &&
    // The page finds out the types a moment after it has opened, and no app takes a file without one.
    files.every(({ mime }) => mime) &&
    Boolean(navigator.canShare?.(files.length > 0 ? { files: empty } : { text }))
  );
}

/** For a post of a thread that is not the first one. */
export function ShareFiles({ files }: { files: FileToPost[] }) {
  return canShare(files, "") && <Share label={`Share ${kindOf(files)}`} files={files} />;
}

/**
 * Opens the share sheet of the system. It gets the files without the text, because some apps drop one of them if both are
 * there.
 */
function Share(props: {
  label: string;
  files: FileToPost[];
  /** If there are no files. */
  text?: string;
  isMain?: boolean;
  onPress?: () => void;
  children?: ReactNode;
}) {
  const { label, files, text, isMain = false, onPress, children } = props;
  const { busy, error, run } = useAction();
  // Before the press, because Safari can refuse the sheet if something takes time in between.
  const here = useLiveQuery(() => filesHere(files), [files.map(({ id }) => id).join()]);
  const loaded = useRef<File[]>(undefined);

  async function share() {
    const ready = here ?? loaded.current;
    loaded.current = ready ?? (await Promise.all(files.map(load)));
    try {
      await navigator.share(files.length > 0 ? { files: loaded.current } : { text });
    } catch (error) {
      const name = error instanceof DOMException && error.name;
      if (name === "NotAllowedError") {
        throw new Error(
          ready
            ? // Chrome takes up to 10 files and 50 MB, and no .mov, and only says so now.
              "Your browser does not share this, maybe because of the number, the size or the type of the files. Use the other buttons here."
            : // It wants a press right before this, and a big file takes longer to load.
              "Everything is ready now. Press the button once more.",
        );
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
        <button
          type="button"
          className={isMain ? "button" : "button secondary"}
          onClick={() => {
            onPress?.();
            run(share);
          }}
        >
          {busy ? "One moment…" : label}
        </button>
        {children}
      </div>
    </>
  );
}

/** Nothing if one of them is missing. That can be a video, which is big and waits until the user asks for it. */
async function filesHere(files: FileToPost[]) {
  const stored = await db.blobs.bulkGet(files.map(({ id }) => id));
  const here = stored.flatMap((one, index) => {
    const file = files[index];
    return one && file ? [toFile(file, one.blob)] : [];
  });
  return here.length === files.length ? here : undefined;
}

async function load(file: FileToPost) {
  const stored = await db.blobs.get(file.id);
  return toFile(file, stored?.blob ?? (await download(file.id)));
}

const toFile = ({ name, mime }: FileToPost, blob: Blob) => new File([blob], name, { type: mime });

/** Videos are only on the server. */
async function download(id: string) {
  const response = await request("GET", `/api/media/${id}`, { timeout: 600_000 });
  if (!response.ok) {
    throw new Error("Piggy could not load the file.");
  }
  return response.blob();
}
