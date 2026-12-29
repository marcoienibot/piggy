import { type DragEvent, useEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { UNDO_MS, useNotify } from "../Notice";
import { type Copy, db, type Post, type Row, type Segment, view } from "../sync/db";
import { newId } from "../sync/ids";
import { filesOf, inOrder, restoreSegment, savePost } from "../sync/mutations";
import { keepFilesOnServer } from "../sync/outbox";
import { keepStorage } from "../sync/useSync";
import { CopyNotice } from "./CopyNotice";
import { MAX_MEDIA, MAX_SEGMENTS, problemWith } from "./limits";
import { SegmentEditor } from "./SegmentEditor";
import { useEdited } from "./useEdited";

/** Edits a draft. There is nothing to save by hand: every change is stored when it happens. */
export function Composer({ id, row }: { id: string; row: Row<"post"> | null }) {
  const stored = useMemo(
    () => ({ value: segmentsOf(view(row)), version: row?.version ?? 0 }),
    [row],
  );
  const { value: segments, edit } = useEdited(
    stored,
    (from: Segment[], to: Segment[], dropCopies: string[] = []) => {
      keepStorage();
      return savePost(db, id, from, to, dropCopies);
    },
  );
  const [problems, setProblems] = useState<string[]>([]);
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
    setProblems(problems);
  }

  function drop(event: DragEvent) {
    if (event.dataTransfer.files.length > 0) {
      event.preventDefault();
      const target = (event.target as Element).closest<HTMLElement>("[data-segment]");
      const segment = segments.find(({ id }) => id === target?.dataset.segment) ?? segments.at(-1);
      if (segment) {
        addFiles(segment, [...event.dataTransfer.files]);
      }
    }
  }

  function addSegment() {
    const added = blankSegment();
    // The keyboard of a phone only opens if the field gets the focus right away.
    flushSync(() => {
      edit((segments) => [...segments, added]);
    });
    fields.current.get(added.id)?.focus();
  }

  function moveSegment(segmentId: string, by: -1 | 1) {
    const button = document.activeElement;
    flushSync(() => {
      edit((segments) => moved(segments, segmentId, by));
    });
    // Moving an element in the page takes the focus away from it.
    if (button instanceof HTMLButtonElement) {
      const other = by === 1 ? button.previousElementSibling : button.nextElementSibling;
      (button.disabled ? (other as HTMLElement) : button).focus();
    }
  }

  function removeSegment(removed: Segment, index: number) {
    const files = inOrder(() => filesOf(db, [removed]));
    if (removed.media_ids.length > 0) {
      keepFilesOnServer(db, UNDO_MS).catch(console.error);
    }
    edit((segments) => segments.filter(({ id }) => id !== removed.id));
    if (removed.text || removed.media_ids.length > 0) {
      notify({
        text: "Post removed from the thread",
        undo: () => inOrder(async () => restoreSegment(db, id, removed, index, await files)),
      });
    }
  }

  function applyCopy(copy: Copy) {
    editSegment(copy.of, { text: copy.text }, [copy.id]);
  }

  function dropCopy(copyId: string) {
    edit((segments) => segments, [copyId]);
  }

  const copies = view(row)?.copies ?? [];
  const known = new Set(segments.flatMap(({ id, media_ids }) => [id, ...media_ids]));

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: the button does the same without a mouse
    <div
      className="composer"
      onDragOver={(event) => {
        if (event.dataTransfer.types.includes("Files")) {
          event.preventDefault();
        }
      }}
      onDrop={drop}
    >
      <p role="alert" className="error">
        {problems.join(" ")}
      </p>
      {copies
        .filter((copy) => !known.has(copy.of))
        .map((copy) => (
          <CopyNotice
            key={copy.id}
            text={copy.text}
            onUse={() =>
              edit((segments) => [...segments, { ...blankSegment(), text: copy.text }], [copy.id])
            }
            onDiscard={() => dropCopy(copy.id)}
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
          fieldRef={(field) => {
            if (field) {
              fields.current.set(segment.id, field);
            }
            return () => {
              fields.current.delete(segment.id);
            };
          }}
          onText={(text) => editSegment(segment.id, { text })}
          onFiles={(files) => addFiles(segment, files)}
          onRemoveMedia={(mediaId) =>
            editSegment(segment.id, {
              media_ids: segment.media_ids.filter((id) => id !== mediaId),
            })
          }
          onUseCopy={applyCopy}
          onDropCopy={dropCopy}
          onMove={(by) => moveSegment(segment.id, by)}
          onRemove={() => removeSegment(segment, index)}
        />
      ))}
      {segments.length < MAX_SEGMENTS && (
        <button type="button" className="button secondary" onClick={addSegment}>
          Add a post to the thread
        </button>
      )}
    </div>
  );
}

function blankSegment(): Segment {
  return { id: newId(), text: "", media_ids: [] };
}

function segmentsOf(post: Post | null) {
  return post?.segments.length ? post.segments : [blankSegment()];
}

function moved(segments: Segment[], id: string, by: -1 | 1) {
  const index = segments.findIndex((segment) => segment.id === id);
  const segment = segments[index];
  return segment ? segments.toSpliced(index, 1).toSpliced(index + by, 0, segment) : segments;
}
