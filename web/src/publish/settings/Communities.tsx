import { type SubmitEvent, useId, useLayoutEffect, useRef, useState } from "react";
import type { NamedChannel } from "../../channels/useChannels";
import { lookUp } from "../../connections/api";
import type { Settings } from "../../sync/db";
import { useAction } from "../../useAction";
import { focusAround } from "../focus";
import type { Field } from "./fields";
import { hasTool } from "./lookups";
import { Select } from "./Select";
import { SettingField } from "./SettingField";
import { ask, useLookup } from "./useLookup";
import { type Place, useSetting } from "./useSetting";

/** Postiz has the same names for the communities of Reddit, Lemmy and Farcaster. */
type Community = Settings & {
  subreddit?: string;
  name?: string;
  id?: string;
  /** What Reddit said when the user added it. The server goes by this. */
  is_flair_required?: boolean;
  flair?: Flair;
};

interface Flair {
  id: string;
  name: string;
}

interface Item {
  /** An AI agent can leave it out. */
  value?: Community;
}

interface Rules {
  allow?: string[];
  is_flair_required?: boolean;
  flairs?: Flair[];
}

interface Props {
  field: Field;
  /** What each community wants to know, such as `subreddit.0.value.title`. */
  itemFields: Field[];
  channel: NamedChannel;
  place: Place;
  hasMedia: boolean;
}

/** The subreddits, communities or channels that get the post, each with a title of its own. */
export function Communities({ field, itemFields, channel, place, hasMedia }: Props) {
  const { value, change, add } = useSetting(place, field.path);
  const items: Item[] = Array.isArray(value) ? value : [];
  const list = useRef<HTMLFieldSetElement>(null);
  const hasNew = useRef(false);

  // The button that was used goes away. The user goes on in the new community, if it asks for anything.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the new one appears after it was stored
  useLayoutEffect(() => {
    const { activeElement: focused, body } = document;
    // Safari does not focus a button on a click, but what is around it.
    const isAround = focused === body || focused === list.current;
    if (hasNew.current && (isAround || focused?.matches(".search *"))) {
      const added = [...(list.current?.querySelectorAll(".community") ?? [])].at(-1);
      const field = added?.querySelector<HTMLElement>("input, select, textarea");
      (field ?? list.current?.querySelector<HTMLElement>(".search input"))?.focus();
    }
    hasNew.current = false;
  }, [items.length]);

  return (
    <fieldset ref={list} data-setting={field.path} tabIndex={-1}>
      <legend>{field.label}</legend>
      {items.map((item, index) => {
        const path = `${field.path}.${index}.value`;
        const { value: community = {} } = item;
        const name = nameOf(community);
        return (
          // The same community can be there twice, with different titles.
          // biome-ignore lint/suspicious/noArrayIndexKey: the fields find their values by index
          <section key={`${index} ${name}`} className="community" aria-label={name}>
            <header>
              <strong>{name}</strong>
              <button
                type="button"
                className="button secondary"
                onClick={({ currentTarget }) => {
                  focusAround(currentTarget);
                  const rest = items.filter((other) => other !== item);
                  change(rest.length > 0 ? rest : null);
                }}
              >
                Remove
              </button>
            </header>
            <CommunityFields
              {...{ channel, place, path }}
              community={community}
              fields={itemFields.filter((field) => field.path.startsWith(`${path}.`))}
            />
          </section>
        );
      })}
      <Search
        channel={channel}
        label={items.length > 0 ? "Add another one" : "Find one"}
        onChoose={async (community) => {
          const rules = await rulesOf(channel, community.subreddit);
          hasNew.current = true;
          await add({ value: { ...community, ...startOf(channel, rules, hasMedia) } });
        }}
      />
    </fieldset>
  );
}

function CommunityFields(props: {
  channel: NamedChannel;
  place: Place;
  path: string;
  community: Community;
  fields: Field[];
}) {
  const { channel, place, path, community } = props;
  const { subreddit = "", is_flair_required = false } = community;
  const isReddit = channel.platform === "reddit" && hasTool(channel, "restrictions");
  const tool = isReddit ? "restrictions" : undefined;
  const rules = useLookup(channel.id, tool, { subreddit }).output as Rules | undefined;
  const { allow = ["self", "link", "media"], flairs: known = [] } = rules ?? {};
  // Without an answer from Postiz, the flair that was chosen is all there is to show.
  const flairs = known.length > 0 || !community.flair ? known : [community.flair];
  const allowed = props.fields.map((field) =>
    field.path === `${path}.type`
      ? { ...field, options: field.options?.filter(({ value }) => allow.includes(`${value}`)) }
      : field,
  );
  return (
    <>
      {allowed.map((field) => (
        <SettingField key={field.path} {...{ field, channel, place }} />
      ))}
      {flairs.length > 0 && (
        <FlairField flairs={flairs} required={is_flair_required} {...{ place, path }} />
      )}
    </>
  );
}

function FlairField(props: { flairs: Flair[]; required: boolean; place: Place; path: string }) {
  const { flairs, required, place, path } = props;
  const { value, change } = useSetting(place, `${path}.flair`);
  const id = useId();
  return (
    <div className="field" data-setting={`${path}.flair`}>
      <label htmlFor={id}>Flair{!required && <span className="muted"> (optional)</span>}</label>
      <Select
        id={id}
        value={(value as { id: string } | undefined)?.id ?? ""}
        required={required}
        options={flairs.map(({ id, name }) => ({ value: id, label: name }))}
        onChange={(id) => change(flairs.find((flair) => flair.id === id) ?? null)}
      />
    </div>
  );
}

function Search(props: {
  channel: NamedChannel;
  label: string;
  onChoose: (community: Community) => Promise<void>;
}) {
  const { channel, label } = props;
  const [word, setWord] = useState("");
  const [found, setFound] = useState<Community[]>();
  const { busy, error, run } = useAction();
  const id = useId();
  const canSearch = hasTool(channel, "subreddits");

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!canSearch) {
      choose({ subreddit: word.trim() });
      return;
    }
    run(async () => {
      const output = await lookUp(channel.id, "subreddits", { word: word.trim() });
      setFound((Array.isArray(output) ? output : []).map((one) => asCommunity(channel, one)));
    });
  }

  function choose(community: Community) {
    run(async () => {
      await props.onChoose(community);
      setWord("");
      setFound(undefined);
    });
  }

  return (
    <form onSubmit={submit} aria-busy={busy} className="search">
      <label htmlFor={id}>{label}</label>
      <div className="actions">
        <input
          id={id}
          type="search"
          required
          value={word}
          autoCapitalize="none"
          onChange={({ currentTarget }) => setWord(currentTarget.value)}
        />
        <button type="submit" className="button secondary">
          {busy ? "One moment…" : canSearch ? "Search" : "Add"}
        </button>
      </div>
      <p role="alert" className="error">
        {error}
      </p>
      <p role="status" className="muted">
        {found?.length === 0 && "Nothing found."}
      </p>
      {found && found.length > 0 && (
        <ul className="chips">
          {found.map((community) => (
            <li key={community.id ?? community.subreddit}>
              <button type="button" className="button secondary" onClick={() => choose(community)}>
                {nameOf(community)}
              </button>
            </li>
          ))}
        </ul>
      )}
    </form>
  );
}

function nameOf({ name, subreddit, id }: Community) {
  return name ?? subreddit ?? id ?? "";
}

/** Only Farcaster goes by the id alone. */
function asCommunity(channel: NamedChannel, found: Record<string, unknown>): Community {
  const { id, name, title } = found as { id: string; name: string; title: string };
  switch (channel.platform) {
    case "reddit":
      return { subreddit: name };
    case "lemmy":
      return { subreddit: name, id: String(id) };
    default:
      return { id: String(id), name: name ?? title };
  }
}

async function rulesOf(channel: NamedChannel, subreddit?: string): Promise<Rules | undefined> {
  if (channel.platform !== "reddit" || !hasTool(channel, "restrictions")) {
    return undefined;
  }
  return (await ask(channel.id, "restrictions", { subreddit: subreddit ?? "" })) as Rules;
}

/** The kind of post that fits what is written, if the subreddit allows it. */
function startOf(channel: NamedChannel, rules: Rules | undefined, hasMedia: boolean): Settings {
  if (channel.platform !== "reddit") {
    return {};
  }
  const fitting = hasMedia ? "media" : "self";
  const { allow = [fitting], is_flair_required = false } = rules ?? {};
  return { type: allow.includes(fitting) ? fitting : allow[0], is_flair_required };
}
