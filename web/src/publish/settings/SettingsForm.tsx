import { isManual } from "../../channels/manual";
import type { NamedChannel } from "../../channels/useChannels";
import { SERVICE_NAMES } from "../../channels/useChannels";
import type { Rules } from "../../rules/useRules";
import { db } from "../../sync/db";
import { inOrder, saveSettings } from "../../sync/mutations";
import type { MediaById, Outgoing } from "../content";
import { Communities } from "./Communities";
import { COMMUNITIES, fieldsFor } from "./fields";
import { SettingField } from "./SettingField";
import type { Place } from "./useSetting";

interface Props {
  rules: Rules;
  channel: NamedChannel;
  outgoing: Outgoing;
  media: MediaById;
  place: Place;
}

/** What nobody expects who only sees the text. */
const NOTES: Record<string, string> = {
  telegram:
    "Piggy sends plain text to Telegram. Readers will see any Markdown you type, including the asterisks in **bold**.",
  discord:
    "Discord reads the text as Markdown, so characters such as * and _ can change how it looks. Mentions such as @everyone are shown in the message, but they notify nobody.",
  devto:
    "The text is Markdown. The first image is the cover, and the others come below the text. Dev.to has no alt text for the cover.",
  wordpress:
    "The text is Markdown. The first image is the cover, and everything else comes below the text.",
};

/** What only this platform wants to know about the post. */
export function SettingsForm({ rules, channel, outgoing, media, place }: Props) {
  const all = fieldsFor(rules, channel, outgoing, media);
  const own = all.filter(({ path }) => !path.startsWith(`${COMMUNITIES}.`));
  const [fields, extra] = [own.filter((one) => !one.isExtra), own.filter((one) => one.isExtra)];
  // An AI agent can have chosen some of them.
  const chosen = extra.filter(({ path }) => outgoing.settings[path] != null).length;
  if (own.length === 0 && channel.reminders === "never") {
    return null;
  }
  return (
    <section className="panel settings" aria-label={`Settings for ${channel.label}`}>
      <h2>Settings for {channel.platformName}</h2>
      {channel.service === "direct" && NOTES[channel.platform] && (
        <p className="muted">{NOTES[channel.platform]}</p>
      )}
      <ReminderChoice channel={channel} isReminder={outgoing.reminder} postId={place.postId} />
      {fields.map((field) =>
        field.kind === "communities" ? (
          <Communities
            key={field.path}
            field={field}
            itemFields={all.filter(({ path }) => path.startsWith(`${COMMUNITIES}.`))}
            hasMedia={outgoing.segments.some(({ media_ids }) => media_ids.length > 0)}
            {...{ channel, place }}
          />
        ) : (
          <SettingField key={field.path} {...{ field, channel, place }} />
        ),
      )}
      {extra.length > 0 && (
        <details>
          <summary>More settings{chosen > 0 && ` (${chosen} chosen)`}</summary>
          <div className="settings">
            {extra.map((field) => (
              <SettingField key={field.path} {...{ field, channel, place }} />
            ))}
          </div>
        </details>
      )}
    </section>
  );
}

function ReminderChoice(props: { channel: NamedChannel; isReminder: boolean; postId: string }) {
  const { channel, isReminder, postId } = props;
  const service = SERVICE_NAMES[channel.service];
  if (channel.reminders === "never") {
    return null;
  }
  if (isManual(channel)) {
    return (
      <p>
        You publish it there by hand. When it is time, Piggy has the text and the files ready for
        you.
      </p>
    );
  }
  if (channel.reminders === "always") {
    return (
      <p>
        {service} cannot publish to this account by itself. It sends a reminder to your phone, and
        you publish the post there.
      </p>
    );
  }
  const choose = (reminder: boolean) =>
    inOrder(() => saveSettings(db, postId, channel.id, { reminder }));
  return (
    <fieldset>
      <legend>Who publishes it</legend>
      <label className="check">
        <input
          type="radio"
          name={`reminder-${channel.id}`}
          checked={!isReminder}
          onChange={() => choose(false)}
        />
        {service} publishes it
      </label>
      <label className="check">
        <input
          type="radio"
          name={`reminder-${channel.id}`}
          checked={isReminder}
          onChange={() => choose(true)}
        />
        I publish it, and {service} reminds me on my phone
      </label>
    </fieldset>
  );
}
