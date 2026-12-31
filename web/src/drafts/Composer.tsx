import { useEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { AiNotice } from "../ai/AiNotice";
import { UNDO_MS, useNotify } from "../Notice";
import { type Copy, db, type Row, type Segment, view } from "../sync/db";
import { newId } from "../sync/ids";
import {
  filesOf,
  inOrder,
  restoreCopies,
  restoreCopyOfText,
  restoreMedia,
  restoreSegment,
} from "../sync/mutations";
import { keepFilesOnServer } from "../sync/outbox";
import { segmentsOf } from "../sync/segments";
import { keepStorage } from "../sync/useSync";
import { CopyNotice } from "./CopyNotice";
import { changeField } from "./changeField";
import type { Fit } from "./fit";
import { focusOnPart, neighborOf } from "./focus";
import { MAX_MEDIA, MAX_SEGMENTS, problemWith } from "./limits";
import { SegmentEditor } from "./SegmentEditor";
import { blankSegment, saveThread, threadOf } from "./thread";
import { useEdited } from "./useEdited";
import { useFileDrop } from "./useFileDrop";

interface Props {
  id: string;
  row: Row<"post"> | null;
  /** Edits the text of this channel instead of the one that all share. */
  channel?: string | null;
  /** How long each post of the thread may be. */
  measure?: (segments: Segment[]) => (Fit | undefined)[];
}

/** Edits a draft. There is nothing to save by hand: every change is stored when it happens. */
export function Composer({ id, row, channel = null, measure }: Props) {
  const stored = useMemo(
    () => ({ value: threadOf(view(row), channel), version: row?.version ?? 0 }),
    [row, channel],
  );
  const { value: segments, edit } = useEdited(
    stored,
    (from: Segment[], to: Segment[], dropCopies: string[] = []) => {
      keepStorage();
      return saveThread(db, id, channel, from, to, dropCopies);
    },
  );
  /** What is wrong with the files that the user chose last, and the post that they were for. */
  const [problem, setProblem] = useState({ part: "", text: "" });
  const fields = useRef(new Map<string, HTMLTextAreaElement>());
  const notify = useNotify();

  const isNew = useRef(row === null);
  useEffect(() => {
    if (isNew.current) {
      fields.current.values().next().value?.focus();
    }
  }, []);

  function editSegment(segmentId: string, change: Partial<Segment>, dropCopies?: string[]) {
    edit(
      (segments) =>
        segments.map((segment) => (segment.id === segmentId ? { ...segment, ...change } : segment)),
      dropCopies,
    );
  }

  /** For a text that comes from a button. The undo of the browser should know it too. */
  function replaceText(segmentId: string, text: string, dropCopies?: string[]) {
    const field = fields.current.get(segmentId);
    if (field) {
      changeField(field, text);
    }
    editSegment(segmentId, { text }, dropCopies);
  }

  async function addFiles({ id: segmentId, media_ids }: Segment, chosen: File[]) {
    const problems = chosen.map(problemWith).filter((problem) => problem !== null);
    const files = chosen
      .filter((file) => problemWith(file) === null)
      .map((file) => ({ id: newId(), file }));
    if (media_ids.length + files.length > MAX_MEDIA) {
      problems.push(`A post can have at most ${MAX_MEDIA} images and videos.`);
    } else if (files.length > 0) {
      try {
        // Before the post refers to them: a browser can be unable to store files, but not texts.
        await db.blobs.bulkPut(files.map(({ id, file }) => ({ id, blob: file, name: file.name })));
        const added = files.map(({ id }) => id);
        edit((segments) =>
          segments.map((segment) =>
            segment.id === segmentId
              ? { ...segment, media_ids: [...segment.media_ids, ...added] }
              : segment,
          ),
        );
      } catch (error) {
        problems.push(
          `This browser cannot store files. It may be out of space, or this is a private window. (${error})`,
        );
      }
    }
    setProblem({ part: segmentId, text: problems.join(" ") });
  }

  const dropTarget = useFileDrop(
    segments.map(({ id }) => id),
    (part, files) => {
      const segment = segments.find(({ id }) => id === part);
      if (segment) {
        addFiles(segment, files);
        // The user can have dropped them far away from it.
        document.querySelector(`[data-segment="${part}"]`)?.scrollIntoView({ block: "nearest" });
      }
    },
  );

  function addSegment() {
    const added = blankSegment();
    // The keyboard of a phone only opens if the field gets the focus right away.
    flushSync(() => {
      edit((segments) => [...segments, added]);
    });
    fields.current.get(added.id)?.focus();
  }

  /** For the two arrows of a post or an image. */
  function move(by: -1 | 1, change: (segments: Segment[]) => Segment[]) {
    const button = document.activeElement;
    flushSync(() => edit(change));
    // Moving an element in the page takes the focus away from it.
    if (button instanceof HTMLButtonElement) {
      const other = by === 1 ? button.previousElementSibling : button.nextElementSibling;
      (button.disabled ? (other as HTMLElement) : button).focus();
    }
  }

  function moveSegment(segmentId: string, by: -1 | 1) {
    move(by, (segments) => moved(segments, ({ id }) => id === segmentId, by));
  }

  function moveMedia(segmentId: string, media: string, by: -1 | 1) {
    move(by, (segments) =>
      segments.map((segment) =>
        segment.id === segmentId
          ? { ...segment, media_ids: moved(segment.media_ids, (id) => id === media, by) }
          : segment,
      ),
    );
  }

  function removeSegment(removed: Segment, index: number) {
    const files = inOrder(() => filesOf(db, [removed]));
    if (removed.media_ids.length > 0) {
      keepFilesOnServer(db, UNDO_MS).catch(console.error);
    }
    focusOnPart(neighborOf(segments, index)?.id);
    edit((segments) => segments.filter(({ id }) => id !== removed.id));
    // Also for a blank one, because the undo before this one can be about it.
    notify({
      text: `Post ${index + 1} removed from the thread`,
      draft: id,
      undo: () => inOrder(async () => restoreSegment(db, id, removed, index, await files, channel)),
    });
  }

  function removeMedia(segment: Segment, index: number, media: string, kind: string) {
    const files = inOrder(() => filesOf(db, [{ ...segment, media_ids: [media] }]));
    keepFilesOnServer(db, UNDO_MS).catch(console.error);
    // There can be room for another one now.
    setProblem({ part: "", text: "" });
    const { media_ids } = segment;
    focusOnPart(neighborOf(media_ids, media_ids.indexOf(media)) ?? segment.id);
    edit((segments) =>
      segments.map((other) =>
        other.id === segment.id
          ? { ...other, media_ids: other.media_ids.filter((id) => id !== media) }
          : other,
      ),
    );
    notify({
      text: `${kind} removed`,
      draft: id,
      undo: () =>
        inOrder(async () => restoreMedia(db, id, segment, index, media, await files, channel)),
    });
  }

  function applyCopy(copy: Copy, { id: segment, text: before }: Segment) {
    focusOnPart(segment);
    replaceText(segment, copy.text, [copy.id]);
    offerUndoOfCopy(copy, segment, before);
  }

  /** The post that it belongs to is gone. */
  function addCopy(copy: Copy) {
    const added = { ...blankSegment(), text: copy.text };
    flushSync(() => edit((segments) => [...segments, added], [copy.id]));
    focusOnPart(added.id);
    // The undo takes the new post away again, and also the button that was pressed.
    offerUndoOfCopy(copy, added.id, "", null);
  }

  function offerUndoOfCopy(copy: Copy, segment: string, before: string, place?: null) {
    notify({
      text: "The other version is used now",
      draft: id,
      place,
      undo: () => inOrder(() => restoreCopyOfText(db, id, copy, { segment, before, channel })),
    });
  }

  function dropCopy(copy: Copy) {
    focusOnPart(known.has(copy.of) ? copy.of : segments[0]?.id);
    edit((segments) => segments, [copy.id]);
    notify({
      text: "Other version discarded",
      draft: id,
      undo: () => inOrder(() => restoreCopies(db, id, copy)),
    });
  }

  const copies = view(row)?.copies ?? [];
  const everywhere = [...segments, ...segmentsOf(view(row))];
  const known = new Set(everywhere.flatMap(({ id, media_ids }) => [id, ...media_ids]));
  const fits = measure?.(segments);

  return (
    <div className="composer">
      {copies
        .filter((copy) => !channel && !known.has(copy.of))
        .map((copy) => (
          <CopyNotice
            key={copy.id}
            text={copy.text}
            onUse={() => addCopy(copy)}
            onDiscard={() => dropCopy(copy)}
          />
        ))}
      {segments.map((segment, index) => (
        <SegmentEditor
          key={segment.id}
          post={id}
          segment={segment}
          index={index}
          count={segments.length}
          copies={copies}
          problem={problem.part === segment.id ? problem.text : ""}
          isDropTarget={dropTarget === segment.id}
          fit={fits?.[index]}
          measure={
            measure && ((text) => measure(segments.with(index, { ...segment, text }))[index])
          }
          fieldRef={(field) => {
            if (field) {
              fields.current.set(segment.id, field);
            }
            return () => {
              fields.current.delete(segment.id);
            };
          }}
          onText={(text) => editSegment(segment.id, { text })}
          onReplaceText={(text) => replaceText(segment.id, text)}
          onFiles={(files) => addFiles(segment, files)}
          onRemoveMedia={(media, kind) => removeMedia(segment, index, media, kind)}
          onMoveMedia={(media, by) => moveMedia(segment.id, media, by)}
          onUseCopy={(copy) => applyCopy(copy, segment)}
          onDropCopy={dropCopy}
          onMove={(by) => moveSegment(segment.id, by)}
          onRemove={() => removeSegment(segment, index)}
        />
      ))}
      <AiNotice />
      {segments.length < MAX_SEGMENTS && (
        <button type="button" className="button secondary" onClick={addSegment}>
          Add a post to the thread
        </button>
      )}
    </div>
  );
}

function moved<T>(items: T[], isIt: (item: T) => boolean, by: -1 | 1) {
  const index = items.findIndex(isIt);
  const item = items[index];
  return item === undefined ? items : items.toSpliced(index, 1).toSpliced(index + by, 0, item);
}
