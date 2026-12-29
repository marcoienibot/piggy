const HELLO = JSON.stringify({
  type: "control_response",
  response: {
    response: {
      account: { apiProvider: "firstParty", subscriptionType: "Plan" },
      models: [{ value: "sonnet", resolvedModel: "claude-sonnet", displayName: "Sonnet" }],
    },
  },
});
const READY = JSON.stringify({
  type: "system",
  subtype: "init",
  tools: ["StructuredOutput"],
  mcp_servers: [],
  apiKeySource: "none",
});

/** A script for a `claude` that says hello, and does what `answer` says when it is asked something. */
export const claude = (answer: string) =>
  `read -r hello; echo '${HELLO}'; read -r prompt || exit 0; echo run >>"$0.runs"; ${answer}`;

/** The answer to every prompt. */
export const says = (text: string) => {
  const result = JSON.stringify({ type: "result", structured_output: { text } });
  return `echo '${READY}'; echo '${result}'`;
};
