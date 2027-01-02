# Let AI agents write drafts

Piggy is also an [MCP](https://modelcontextprotocol.io) server. An agent can read your posts and write drafts, and you
edit and publish them. **An agent cannot publish, schedule, retry, take back or delete a post**, and it cannot connect
an account. There is no tool for that. But it can rewrite and shorten a draft, and Piggy keeps no copy of what was there
before.

## Connect an agent

Create a token in the settings of Piggy, under "AI agents", with the name of the agent. Drafts that it works on show this name. Piggy
shows the token once, together with what to enter in each program:

```sh
claude mcp add --transport http --scope user piggy https://piggy.example.com/mcp --header "Authorization: Bearer YOUR_TOKEN"
```

```toml
# Codex: ~/.codex/config.toml
[mcp_servers.piggy]
url = "https://piggy.example.com/mcp"
http_headers = { Authorization = "Bearer YOUR_TOKEN" }
```

Every other client that knows "streamable HTTP" and lets you set a header works too: the address is the one of Piggy with
`/mcp`, and the header is `Authorization: Bearer YOUR_TOKEN`.

| Client | |
|---|---|
| Claude Code, Codex | Tested. |
| claude.ai and the Claude apps | Should work, but is not tested. [Add a custom connector](https://claude.com/docs/connectors/custom/remote-mcp) with the token as its API key. Anthropic connects from its own servers, so Piggy has to be reachable from the internet. |
| ChatGPT | **Cannot connect.** Its [custom MCP servers](https://developers.openai.com/api/docs/guides/developer-mode) sign in with OAuth or not at all, and Piggy has no OAuth. The same is true for every client that only knows OAuth. |

**Who has a token can read all your posts**, also the published ones, and change every draft, not only their own. It opens nothing
else: not the web app, your keys, or the settings. Revoke it in the settings when you do not need it any more.

## What an agent can do

| Tool | |
|---|---|
| `list_channels` | The connected channels, also those on which you publish by hand, and which of them seem to be the same account, so that a post does not appear there twice. |
| `get_channel_rules` | Limits, media and settings of a channel, and the settings you used last. |
| `create_draft` | A post or a thread, the channels for it, and texts and settings for single channels. |
| `read_draft` | A post with everything in it, its `version`, and what is wrong on each channel. |
| `list_drafts` | The drafts, the last changed first. |
| `update_draft` | Changes a draft, starting from the `version` that the agent read. |
| `attach_file` | Adds an image with an alt text, or a video. |

Every change answers with the problems on each chosen channel, from the same rules as the web app, so the agent can fix
them. It appears in open browsers at once.

**An agent does not overwrite what you wrote since it read the draft.** Changes in different places are merged. If you both
changed the same words, yours stay, and the text of the agent becomes a copy below the post that you can put back or
discard. Channels, settings, posts and files that you changed or removed in the meantime stay the way you want them. Two
things to know:

- What counts is what reached Piggy. If you were offline and an agent changed the same words first, its text stays, and
  yours becomes the copy, as with two devices of your own.
- For the order of the posts and the channels there are no copies. The last change counts.

An agent does not see what you wrote for a channel that you took out again. And **it can only choose settings that the
form of the web app shows you**. Piggy refuses the others, because you would publish something that you did not see. The
same goes for a name with an id that you never chose together, such as the name of one community with the id of another.

**A post that is scheduled, published, on its way, or perhaps on its way is read-only** for agents. If publishing certainly
failed, or if you took the post back, it is a draft again. Only you can say that you have published one by hand.

**The web app shows which drafts an agent worked on**, with the name of the first one, and asks you to look at texts and
settings that you have not opened before it publishes them. While a draft is open, it does the same for every channel and
text that changes in another tab.

**An agent can tag somebody in your address book** with their name, as in `@{Alice Rossi}`, but it cannot list who is in
it. If there is nobody with a name, the problems of each channel say so. So an agent can find out whether somebody is in
it.

## Images

`attach_file` does not take the image itself. It answers with an address that works once, for 15 minutes, and the agent
sends the file there with `curl`. The other two ways are worse:

- An image inside of the call would have to be written by the model, character by character. That is slow and expensive, and
  fails for anything but tiny images.
- A web address would let an agent, or a text that fooled it, make your server open addresses in your own network. And
  most images are on the computer of the agent.

So an agent that cannot run commands cannot add files. It is told to ask you to add them in Piggy.

If the agent gives an image no alt text, the AI of Piggy writes one, as for the images that you add yourself, unless you
turned that off. What the agent wrote counts like what you wrote: the AI never replaces it.

## Limits

One draft per call, with at most 100 posts and 100,000 characters. 50 files for each post, and 1 GB for a file. 1 MB for
a call. 120 requests a minute for each token. 50 tokens. Once 20 copies wait for you below a draft, agents cannot change
it until you chose between them.

## For developers

The server keeps no sessions and no connections, so agents that go away leave nothing behind. It answers every request
at once with JSON, and understands MCP 2026-07-28 as well as clients from before that start with `initialize`.

What an agent read is the base of the merge, so Piggy keeps it for a week, at most 200 versions. After that, the agent has to
read the draft again. Each version works for one change, and the answer has the next one. So an agent that did not get an
answer cannot make the same change twice.

Requests from web pages of another origin are refused, and the cookie of the web app does not open `/mcp`.
