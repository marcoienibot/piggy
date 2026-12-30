import { useCallback, useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { ChannelName, PlatformMark } from "../channels/ChannelName";
import { listed, type NamedChannel, useChannels } from "../channels/useChannels";
import { db, type Row, rowsOf, view } from "../sync/db";
import {
  type Account,
  connectAccount,
  disconnectAccount,
  getAccounts,
  refreshAccount,
  replaceLogin,
} from "./api";
import { Connected } from "./Connected";
import { Loading } from "./Loading";
import { LoginForm, type Values } from "./LoginForm";
import { NETWORKS } from "./networks";

/** The accounts that Piggy publishes to by itself. */
export function Accounts() {
  const [accounts, setAccounts] = useState<Account[]>();
  const [error, setError] = useState("");
  const [isAdding, setIsAdding] = useState(false);
  const channels = useChannels();
  const heading = useRef<HTMLHeadingElement>(null);
  const addButton = useRef<HTMLButtonElement>(null);

  // Answers can overtake each other, and only the one to the latest request counts.
  const latest = useRef(0);
  const load = useCallback(async () => {
    latest.current += 1;
    const request = latest.current;
    setError("");
    try {
      const accounts = await getAccounts();
      if (request === latest.current) {
        setAccounts(accounts);
      }
    } catch (error) {
      if (request === latest.current) {
        setError(error instanceof Error ? error.message : String(error));
      }
    }
  }, []);
  // Another device can change accounts too, and sync brings only their channels.
  const states =
    channels &&
    [...channels.values()]
      .filter(({ service }) => service === "direct")
      .map(({ id, state }) => `${id} ${state}`)
      .join();
  useEffect(() => {
    if (states !== undefined) {
      load();
    }
  }, [load, states]);

  /** What was asked before does not know of this change. */
  function change(update: (accounts: Account[]) => Account[]) {
    setAccounts((accounts = []) => update(accounts));
    load();
  }

  function store(account: Account) {
    change((accounts) => {
      const index = accounts.findIndex(({ channel }) => channel === account.channel);
      return index < 0 ? [...accounts, account] : accounts.with(index, account);
    });
  }

  // The button that was used goes away with the form, and the focus must not get lost with it.
  function cancel() {
    flushSync(() => setIsAdding(false));
    addButton.current?.focus();
  }

  function add(account: Account) {
    flushSync(() => {
      store(account);
      setIsAdding(false);
    });
    document.getElementById(headingId(account))?.focus();
  }

  return (
    <section className="panel" aria-label="Accounts">
      <h2 ref={heading} tabIndex={-1}>
        Accounts
      </h2>
      <p>
        Piggy publishes to your accounts on {listed(NETWORKS.map(({ name }) => name))} by itself. It
        needs no other service for that.
      </p>
      {accounts && accounts.length > 0 && (
        <div className="accounts">
          {accounts.map((account) => (
            <AccountItem
              key={account.channel}
              account={account}
              channel={channels?.get(account.channel)}
              onChange={store}
              onRemoved={() => {
                change((accounts) => accounts.filter(({ channel }) => channel !== account.channel));
                heading.current?.focus();
              }}
            />
          ))}
        </div>
      )}
      {(!accounts || error) && <Loading error={error} onRetry={load} />}
      {accounts && !isAdding && (
        <button type="button" ref={addButton} className="button" onClick={() => setIsAdding(true)}>
          Add an account
        </button>
      )}
      {accounts && isAdding && <NewAccount onConnected={add} onCancel={cancel} />}
    </section>
  );
}

const headingId = ({ channel }: Account) => `account-${channel}`;

function NewAccount(props: { onConnected: (account: Account) => void; onCancel: () => void }) {
  const [network, setNetwork] = useState(NETWORKS[0]);
  const [isTrying, setIsTrying] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);
  // It opens below all accounts.
  useEffect(() => heading.current?.focus(), []);

  async function connect(login: Values) {
    setIsTrying(true);
    try {
      props.onConnected(await connectAccount(network.id, login));
    } finally {
      setIsTrying(false);
    }
  }

  return (
    <>
      <h3 ref={heading} tabIndex={-1}>
        Add an account
      </h3>
      {/* Another network has another form, and the answer for this one would get lost. */}
      <fieldset disabled={isTrying}>
        <legend>Network</legend>
        <div className="chips">
          {NETWORKS.map((one) => (
            <label key={one.id} className="chip">
              <input
                type="radio"
                name="network"
                checked={one === network}
                onChange={() => setNetwork(one)}
              />
              <PlatformMark name={one.name} />
              {one.name}
            </label>
          ))}
        </div>
      </fieldset>
      <LoginForm key={network.id} login={network} onSubmit={connect} onCancel={props.onCancel} />
    </>
  );
}

function AccountItem(props: {
  account: Account;
  /** Missing until it arrives by sync. */
  channel?: NamedChannel;
  onChange: (account: Account) => void;
  onRemoved: () => void;
}) {
  const { account, channel, onChange, onRemoved } = props;
  const heading = useRef<HTMLHeadingElement>(null);
  // A newer server can have more networks than this version of the app.
  const network = NETWORKS.find(({ id }) => id === account.network);
  const name = channel?.label ?? network?.name ?? account.network;
  const secret = network?.secret ?? "token";
  // Publishing can show that the token does not work any more, after the last check.
  const problem = (channel?.state === "reconnect" && channel.note) || account.error;
  return (
    <section className="account" aria-label={name}>
      <h3 ref={heading} id={headingId(account)} tabIndex={-1}>
        {channel ? <ChannelName channel={channel} /> : name}
      </h3>
      {channel?.state === "gone" ? (
        <p className="error">This account is not connected any more.</p>
      ) : (
        <Connected
          name={name}
          secret={secret}
          where={whereOf(account)}
          checkedAt={account.checked_at}
          problem={problem}
          heading={heading}
          countPosts={() => countWaitingPosts(account.channel)}
          removal={(waiting) => <Removal {...{ name, secret, waiting }} />}
          form={
            network &&
            ((close) => (
              <LoginForm
                login={network}
                known={account}
                onSubmit={async (values) => {
                  onChange(await replaceLogin(account, values));
                  close();
                }}
                onCancel={close}
              />
            ))
          }
          onRefresh={async () => onChange(await refreshAccount(account.channel))}
          onRemove={async () => {
            await disconnectAccount(account.channel);
            onRemoved();
          }}
        />
      )}
    </section>
  );
}

function whereOf({ server, bot }: Account) {
  if (server) {
    // Such as "example.social" or "example.com/blog".
    const { host, pathname } = new URL(server);
    return `${host}${pathname}`.replace(/\/$/, "");
  }
  return bot ? `the bot @${bot}` : "";
}

function Removal(props: { name: string; secret: string; waiting: number }) {
  const { name, secret, waiting } = props;
  return (
    <>
      Piggy forgets the {secret}, and you cannot publish to {name} until you add it again.{" "}
      {waiting > 0 && (
        <strong>
          {waiting === 1
            ? "1 post waits in Piggy for this account. It does not go out unless you add the account again before its time."
            : `${waiting} posts wait in Piggy for this account. They do not go out unless you add the account again before their time.`}
        </strong>
      )}
    </>
  );
}

/** How many posts Piggy keeps for an account until they are due. */
async function countWaitingPosts(channel: string) {
  const deliveries = (await rowsOf(db, "delivery").toArray()) as Row<"delivery">[];
  const known = deliveries.map(view);
  return known.filter((one) => one?.channel === channel && one.state === "pending").length;
}
