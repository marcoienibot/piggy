import type { Service } from "./api";
import type { Field, Login } from "./LoginForm";

const API_KEY: Field = { name: "api_key", label: "API key", kind: "secret" };

export const SERVICES: Record<Service, Login & { goodFor: string }> = {
  buffer: {
    goodFor:
      "An online service. You connect X, LinkedIn, Instagram, Threads, TikTok and other accounts there.",
    fields: [API_KEY],
    Steps: () => (
      <p>
        Create a key in the{" "}
        <a href="https://publish.buffer.com/settings/api" target="_blank" rel="noreferrer">
          API settings of Buffer
        </a>{" "}
        with these permissions: <code>account:read</code>, <code>posts:read</code>,{" "}
        <code>posts:write</code> and <code>assets:write</code>.
      </p>
    ),
  },
  postiz: {
    goodFor:
      "An open source program for a server of your own. It knows more networks, such as Reddit, but you have to register an app with most of them.",
    fields: [
      {
        name: "url",
        label: "Address of Postiz",
        kind: "address",
        placeholder: "https://postiz.example.com",
      },
      API_KEY,
    ],
    Steps: () => (
      <p>In Postiz, open Settings, then Developers, and copy the key of the public API.</p>
    ),
  },
};
