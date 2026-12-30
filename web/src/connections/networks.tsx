import type { Login, Values } from "./LoginForm";

/** A network that Piggy publishes to by itself, and what it needs for that. */
export interface Network extends Login {
  /** As in the catalog. */
  id: string;
  name: string;
  /** What the user pastes, for sentences. */
  secret: string;
}

/** In the order in which the user can choose them. */
export const NETWORKS: [Network, ...Network[]] = [
  {
    id: "mastodon",
    name: "Mastodon",
    secret: "token",
    fields: [
      {
        name: "server",
        label: "Address of your server",
        kind: "address",
        placeholder: "https://mastodon.social",
      },
      { name: "token", label: "Access token", kind: "secret" },
    ],
    Steps: MastodonSteps,
  },
];

function MastodonSteps({ values }: { values: Values }) {
  const page = pageOf(values.server ?? "", "/settings/applications/new");
  return (
    <ol className="steps">
      <li>
        On your server, open Preferences, then Development, then New application.{" "}
        {page && (
          <a href={page} target="_blank" rel="noreferrer">
            Open that page
          </a>
        )}
      </li>
      <li>
        Enter a name such as “Piggy”, which Mastodon shows below your posts. Leave the redirect URI
        as it is.
      </li>
      <li>
        Under Scopes, choose only <code>profile</code>, <code>read:statuses</code>,{" "}
        <code>write:statuses</code> and <code>write:media</code>. An old server has{" "}
        <code>read:accounts</code> instead of <code>profile</code>.
      </li>
      <li>Submit it, open the new application, and copy “Your access token”.</li>
    </ol>
  );
}

/** A page of the server that the user is entering, as soon as that looks like an address. */
function pageOf(server: string, path: string): string | null {
  const text = server.trim();
  const address = text.includes("://") ? text : `https://${text}`;
  const url = URL.canParse(address) ? new URL(path, address) : null;
  return url?.protocol === "https:" && url.hostname.includes(".") ? url.href : null;
}
