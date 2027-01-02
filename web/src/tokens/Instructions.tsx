import { Copyable } from "../Copyable";

/** How to add Piggy to the programs that people use. docs/MCP.md has more. */
export function Instructions({ token = "YOUR_TOKEN" }: { token?: string }) {
  // The server refuses to work at any other address than its public one.
  const url = `${location.origin}/mcp`;
  const header = `Authorization: Bearer ${token}`;
  return (
    <div className="instructions">
      <h3>Claude Code</h3>
      <Copyable
        isCode
        label="Command for Claude Code"
        text={`claude mcp add --transport http --scope user piggy ${url} --header "${header}"`}
      />
      <h3>Codex</h3>
      <p>
        Add this to <code>~/.codex/config.toml</code>:
      </p>
      <Copyable
        isCode
        label="Configuration for Codex"
        text={`[mcp_servers.piggy]\nurl = "${url}"\nhttp_headers = { Authorization = "Bearer ${token}" }`}
      />
      <h3>Another agent</h3>
      <p>
        Add an MCP server of the type “streamable HTTP” with this address, and with this header for
        every request:
      </p>
      <Copyable isCode label="Address" text={url} />
      <Copyable isCode label="Header" text={header} />
    </div>
  );
}
