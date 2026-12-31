# Terms of service

What the terms of the other services mean for you and for Piggy. Checked on 29 December 2026, Mastodon, Bluesky, Telegram,
Discord and Dev.to a day later. This is a careful reading, not legal advice, and terms change: the links go to the
originals.

Piggy is made for **one person who uses their own accounts**. All of this holds only as long as that is true.

Piggy is not made, checked or endorsed by Mastodon, Bluesky, Telegram, Discord, Dev.to, WordPress, Buffer, Postiz,
Anthropic or OpenAI, and none of them gives any warranty or takes any liability for it.

## Mastodon

- **Each server has its own rules**, and no rules apply to all of them. Yours are at `https://<your server>/about`. Piggy
  uses the official API, with an application that you create in your own account.
- **Say so if an AI wrote it.** The rules of [mastodon.social](https://mastodon.social/about) want that "use of generative AI
  must be disclosed", and that accounts do not "solely post AI-generated content". Other servers can be stricter. Piggy
  adds no such note. If its AI buttons or an agent helped you with a post, you have to say so in it yourself.

## Bluesky

- **Posting to your own account by a program is welcome.** The
  [guide for bots](https://atproto.com/guides/bot-tutorial) says so for programs that post at regular times, and that they
  may only like, repost or answer posts of others if these people asked for it. Piggy does nothing of that.
- **No spam.** The [guidelines for developers](https://bsky.network/docs/developer-guidelines) and the
  [community guidelines](https://bsky.social/about/support/community-guidelines) forbid it, and to get around the limits.
  Piggy stops when Bluesky says that it is too much.
- **Is it a bot?** If an account mostly posts by itself, the guide wants a label for it on the profile. For posts that you
  write and schedule yourself, nothing asks for that.
- **You answer for what is done with your login.** The [terms](https://bsky.social/about/support/tos) say nothing about
  programs like Piggy. If your account is on a server that is not run by Bluesky, that one has its own rules.

## Telegram

- **You are the developer of your bot.** Whoever creates a bot accepts the
  [terms for bot developers](https://telegram.org/tos/bot-developers), also if the bot only publishes for them.
- **Keep the token secret** (4.5). What somebody else does with it counts as done by you. If it got out, `/token` in
  @BotFather replaces it.
- **No spam, and no way around the limits** (5.2). Piggy sends only what you publish, leaves a second between the posts of a
  thread, and waits when Telegram says so.
- **A bot needs a privacy policy** (4). Without one of your own, the standard one of Telegram applies. Piggy stores nothing
  about the people in your channels and groups. When it looks for the chats of your bot, it only shows their names to you.

## Discord

- **You are the developer of your bot.** So the
  [terms for developers](https://support-dev.discord.com/hc/en-us/articles/8562894815383-Discord-Developer-Terms-of-Service)
  and the [policy](https://support-dev.discord.com/hc/en-us/articles/8563934450327-Discord-Developer-Policy) apply to you.
  Only parts of these two pages were checked here, because they do not open for programs. Read them yourself.
- **Only a bot, never your own account.** Discord
  [forbids](https://docs.discord.com/developers/topics/oauth2#bot-vs-user-accounts) to automate the account of a person. So
  Piggy takes the token of a bot, and nobody should paste another one.
- **Keep the token secret.** Whoever has it can do everything that the bot may do. If it got out, reset it on the page
  “Bot” of your application.
- **No messages that nobody asked for.** Piggy only writes into the channel that you chose, and mentions notify nobody.
- **An app needs a privacy policy.** The terms want one that says what the app does with the data of people. Piggy reads
  the messages of the channel only to find its own posts, and stores nothing about the people there.

## Dev.to

- **Your own articles are what the API is for.** Dev.to [asks programs](https://dev.to/llms.txt) to publish only what the
  owner of the account wants, to say who they are, and to respect the limits. Piggy does all of that.
- **Say how much of it an AI wrote.** Dev.to has a setting for that, and wants it to be true. So Piggy asks you for each
  article. If its AI buttons or an agent helped you with the text, choose “Some of it, or it helped”.
- **It is a place for articles.** The [terms](https://dev.to/terms) (section 11) want posts with substantial content. They
  do not allow posts that are mostly there for promotion or for links to somewhere else. So a short post for other
  networks does not belong there.

## WordPress

It is your own site, so there are no terms of a network. Your host can have rules, and the ones of WordPress.com are not
checked here. Piggy contains nothing of WordPress, and only talks to its public API over HTTP.

## Buffer

- **Your own use is what the API is for.** The [terms](https://buffer.com/legal) (section 6.1) license it "to enable you
  to integrate your systems and tools with the Service", also on the free plan. Nothing in them forbids using
  another tool, such as Postiz, for other networks.
- **Use one Buffer account.** Section 5.2 forbids to "circumvent any feature of the Service". Opening several free
  accounts to get more channels could count as that.
- **Stay within the [limits](https://developers.buffer.com/llms.txt).** Piggy sends few requests, and stops when Buffer says
  so. It asks about a post only after it was due, if it is unclear whether it arrived, once after a start, and when you
  want to know. [The plan](PLAN.md#publishing) has the numbers.
- **Whoever publishes Piggy, or a version of it,** should read the separate API Terms on the same page, last changed on
  5 August 2026. They are for software that is given to others. Among other things, they do not allow
  - to put anything of Buffer under an open source license (5.7). The program contains nothing of Buffer, only requests of
    its own. But the tests in the repository use a part of the public schema of its API,
    [`buffer.graphql`](../web/e2e/fakes/buffer.graphql). Read strictly, the MIT license of Piggy cannot cover that file.
  - to call a program an official or approved Buffer product, or to have "Buffer" in its name (12.3).
  - "automated queries on the API" (4.2 n). Buffer itself [invites](https://developers.buffer.com/llms.txt) people to connect
    it "to your agents, automation tools", so this can hardly mean every program. It is one more reason for
    Piggy to only send what the user asked for.

## Postiz

You run your own copy, which is free software under the
[AGPL](https://github.com/gitroomhq/postiz-app/blob/main/LICENSE). Piggy only talks to its public API over HTTP and
contains nothing of it. For each social network, you register an app of your own there, so its terms for developers
apply to you.

## Claude

- **Allowed for your own use.** With your Claude plan signed in, `claude -p`
  ["still draws"](https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan) from the
  limits of your subscription.
- **Not for other people.** Anthropic [does not permit](https://code.claude.com/docs/en/legal-and-compliance) apps "to
  route requests through Free, Pro, Max, or Ultra plan credentials on behalf of their users", or to "collect, store, or
  intermediate" credentials of Claude. That is why Piggy has one owner, runs the unchanged `claude` program that you
  signed in to yourself, and never reads its credentials.

## Codex

- **Allowed for a tool that you run yourself.** Codex can be used with a ChatGPT plan.
- **Not for a hosted or commercial service.** OpenAI [writes](https://learn.chatgpt.com/docs/app-server) that the sign-in
  of its app server "has never been permitted for commercial or hosted services". For local and open source apps, it
  recommends to migrate to [Sign in with ChatGPT](https://developers.openai.com/siwc/token-sharing-open-source). Piggy
  does not use the app server but `codex exec`. Moving to the new sign-in is a possible next step, and would also save
  starting a program.
