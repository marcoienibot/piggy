import { type Channels, channelOf, listed, type NamedChannel } from "../channels/useChannels";
import { CopyNotice } from "../drafts/CopyNotice";
import { NAME } from "../people/names";
import type { PostRules } from "../people/people";
import type { Post, Segment } from "../sync/db";
import { asTyped, mediaOf, segmentsOf } from "../sync/segments";
import { isBlank, isChanged, type MediaById, withAltTexts } from "./content";
import { isLive, isOpen, type Progress } from "./progress";
import { lookOf, Texts } from "./Texts";

/** `null`: the text that the channels share. */
interface Text {
  channel: string | null;
  segments: Segment[];
}

/**
 * What nothing else on the page shows: changes that another device made after the post went out, texts that no
 * channel uses, and words that lost. The user could delete them without knowing.
 */
export function HiddenTexts(props: {
  post: Post;
  progress: Progress[];
  channels: Channels;
  media: MediaById;
  rules?: PostRules;
  /** The channels whose texts can be edited here, like the shared one. `null`: nothing can. */
  tabs: NamedChannel[] | null;
}) {
  const { post, progress, channels, media, rules, tabs } = props;
  const live = progress.filter(isLive);
  // An alt text that is not loaded yet is not a change.
  const isLoaded = mediaOf(segmentsOf(post)).every((id) => media.has(id));
  if (!isLoaded) {
    return null;
  }

  const isHere = ({ channel }: Text) =>
    tabs !== null && (channel === null || tabs.some(({ id }) => id === channel));
  const here = textsOf(post).filter(isHere);
  const others = textsOf(post).filter((text) => !isHere(text));
  const look = ({ segments }: Text) => lookOf(withAltTexts(segments, media));
  // What failed is only on the page while nothing can be edited.
  const sent = tabs === null ? progress : live;
  const isShown = (text: Text) =>
    sent.some((one) => lookOf(asTyped(one)) === look(text)) ||
    here.some((other) => look(other) === look(text));
  const hidden = others.filter((text) => !isBlank(text.segments) && !isShown(text));

  const labelOf = (channel: string) => channelOf(channels, channel).label;
  const usersOf = (text: Text) =>
    live.filter(({ channel }) =>
      text.channel === null ? !post.variants[channel]?.segments : text.channel === channel,
    );
  const isOld = (one: Progress) =>
    rules && isChanged(rules, channelOf(channels, one.channel), post, media, one);
  const isOnTheWay = live.some(isOpen);
  const hasNames = segmentsOf(post).some(({ text }) => NAME.test(text));
  return (
    <>
      {(hidden.some((text) => usersOf(text).length > 0) || live.filter(isOpen).some(isOld)) && (
        <p className="warning">
          The draft{hasNames && " or the address book"} was changed after this. The changes{" "}
          {isOnTheWay ? "do not go out" : "were not published"}.
        </p>
      )}
      {hidden.map((text) => {
        const users = usersOf(text).map(({ channel }) => labelOf(channel));
        const unused = text.channel ? `The text for ${labelOf(text.channel)}` : "The shared text";
        const title = users.length > 0 ? `The draft now, for ${listed(users)}` : unused;
        const notChosen = "This channel is not chosen, so the text is not published.";
        const wasNot = isOnTheWay ? "It does not go out." : "It was not published.";
        const note = live.length === 0 ? notChosen : wasNot;
        return (
          <Texts
            key={text.channel}
            name={title}
            title={title}
            note={users.length > 0 ? undefined : note}
            segments={withAltTexts(text.segments, media)}
          />
        );
      })}
      {hiddenCopies(post, sent, here, tabs === null ? null : others).map(({ id, text }) => (
        <CopyNotice key={id} text={text} />
      ))}
    </>
  );
}

function textsOf(post: Post): Text[] {
  const own = Object.entries(post.variants).flatMap(([channel, { segments }]) =>
    segments ? [{ channel, segments }] : [],
  );
  return [{ channel: null, segments: post.segments }, ...own];
}

/** The composer shows those of the texts that are here, and those of texts that nobody has any more. */
function hiddenCopies(post: Post, progress: Progress[], here: Text[], others: Text[] | null) {
  const [shown, hidden] = [idsIn(here), idsIn(others ?? [])];
  const published = progress.flatMap((one) => asTyped(one).map(({ text }) => text));
  return post.copies.filter(
    ({ of, text }) =>
      !published.includes(text) && !shown.includes(of) && (others === null || hidden.includes(of)),
  );
}

function idsIn(texts: Text[]) {
  return texts.flatMap(({ segments }) =>
    segments.flatMap(({ id, media_ids }) => [id, ...media_ids]),
  );
}
