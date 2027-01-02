import { type ClipboardEvent, type RefCallback, useId, useRef } from "react";
import { Link } from "react-router";
import { AiEditor } from "../ai/AiEditor";
import { useFollow } from "../ai/AiWork";
import { Icon } from "../Icon";
import { IconButton } from "../IconButton";
import { ICONS } from "../icons";
import { Suggestions } from "../people/Suggestions";
import { useTagging } from "../people/useTagging";
import type { Copy, Segment } from "../sync/db";
import { useIsAdding } from "./adding";
import { CopyNotice } from "./CopyNotice";
import { FitCounter } from "./FitCounter";
import type { Fit } from "./fit";
import { GrowingTextarea } from "./GrowingTextarea";
import { ItemButtons } from "./ItemButtons";
import { ACCEPTED_TYPES, MAX_TEXT } from "./limits";
import { MediaItem } from "./MediaItem";

interface Props {
  post: string;
  segment: Segment;
  index: number;
  count: number;
  copies: Copy[];
  /** What is wrong with the files that were chosen for this post. */
  problem: string;
  /** Files that the user is dragging would go here. */
  isDropTarget: boolean;
  fit?: Fit;
  /** How long another text would be in the place of this one. */
  measure?: (text: string) => Fit | undefined;
  fieldRef: RefCallback<HTMLTextAreaElement>;
  /** The user types. */
  onText: (text: string) => void;
  /** The text comes from a button. */
  onReplaceText: (text: string) => void;
  onFiles: (files: File[]) => void;
  /** Missing if the text fits, or if it cannot be split. */
  onSplit?: () => void;
  /** Why it cannot be split here. */
  splitProblem?: string;
  /** `kind` is "Image" or "Video". */
  onRemoveMedia: (id: string, kind: string) => void;
  onMoveMedia: (id: string, by: -1 | 1) => void;
  onUseCopy: (copy: Copy) => void;
  onDropCopy: (copy: Copy) => void;
  onMove: (by: -1 | 1) => void;
  /** Adds a post below this one. */
  onAdd?: () => void;
  onRemove: () => void;
}

/** One post of the thread. */
export function SegmentEditor(props: Props) {
  const { segment, index, count, copies, fit, isDropTarget } = props;
  const fitId = useId();
  const picker = useRef<HTMLInputElement>(null);
  const isAdding = useIsAdding(segment.id);
  const follow = useFollow();
  const tagging = useTagging((text) => {
    follow(segment.id, text);
    props.onReplaceText(text);
  });
  const name = count > 1 ? `Post ${index + 1} of ${count}` : "Post";

  function paste(event: ClipboardEvent) {
    const { files, types } = event.clipboardData;
    // Office apps add a picture of the text they copy.
    if (files.length > 0 && !types.includes("text/plain")) {
      event.preventDefault();
      props.onFiles([...files]);
    }
  }

  return (
    <section
      className={isDropTarget ? "panel segment drop-target" : "panel segment"}
      aria-label={name}
      data-segment={segment.id}
      tabIndex={-1}
    >
      {count > 1 && (
        <header>
          <h2>{name}</h2>
          <ItemButtons
            {...{ index, count }}
            name={`post ${index + 1}`}
            onMove={props.onMove}
            onRemove={props.onRemove}
          >
            {props.onAdd && (
              <IconButton
                icon={ICONS.add}
                label={`Add a post below post ${index + 1}`}
                data-add-post
                onClick={props.onAdd}
              />
            )}
          </ItemButtons>
        </header>
      )}
      <div className="tagging" {...tagging.box}>
        <GrowingTextarea
          ref={props.fieldRef}
          aria-label={count > 1 ? `Text of post ${index + 1}` : "Text"}
          value={segment.text}
          onChange={(text) => {
            follow(segment.id, text);
            props.onText(text);
          }}
          onPaste={paste}
          maxLength={MAX_TEXT}
          placeholder={index === 0 ? "What do you want to say?" : "And then?"}
          overflowAt={fit?.overflowAt}
          aria-describedby={fit && fitId}
          {...tagging.field}
        />
        <Suggestions {...tagging.list} />
      </div>
      {fit && <FitCounter id={fitId} fit={fit} />}
      {props.onSplit && (
        <button type="button" className="button secondary" onClick={props.onSplit}>
          Split into posts
        </button>
      )}
      {props.splitProblem && <p className="muted">{props.splitProblem}</p>}
      <AiEditor
        id={segment.id}
        text={segment.text}
        measure={props.measure}
        onText={props.onReplaceText}
      >
        <IconButton
          icon={ICONS.image}
          label="Add images or videos"
          onClick={() => picker.current?.click()}
        />
        {tagging.isEmpty ? (
          // With words, because it leaves the page.
          <Link className="button secondary quiet" to="/settings/general#address-book">
            <Icon path={ICONS.at} />
            Tag somebody
          </Link>
        ) : (
          <IconButton icon={ICONS.at} label="Tag somebody" onClick={tagging.start} />
        )}
      </AiEditor>
      <input
        ref={picker}
        type="file"
        hidden
        multiple
        accept={ACCEPTED_TYPES.join()}
        onChange={({ currentTarget }) => {
          props.onFiles([...(currentTarget.files ?? [])]);
          // Otherwise choosing the same file again does nothing.
          currentTarget.value = "";
        }}
      />
      <p role="alert" className="error">
        {props.problem}
      </p>
      {copies
        .filter((copy) => copy.of === segment.id)
        .map((copy) => (
          <CopyNotice
            key={copy.id}
            text={copy.text}
            onUse={() => props.onUseCopy(copy)}
            onDiscard={() => props.onDropCopy(copy)}
          />
        ))}
      {segment.media_ids.length > 0 && (
        <ul className="media">
          {segment.media_ids.map((id, index) => (
            <MediaItem
              key={id}
              id={id}
              post={props.post}
              copies={copies.filter((copy) => copy.of === id)}
              index={index}
              count={segment.media_ids.length}
              onRemove={(kind) => props.onRemoveMedia(id, kind)}
              onMove={(by) => props.onMoveMedia(id, by)}
              onDropCopy={props.onDropCopy}
            />
          ))}
        </ul>
      )}
      <p role="status" className="muted">
        {isAdding && <span className="late">Adding files…</span>}
      </p>
    </section>
  );
}
