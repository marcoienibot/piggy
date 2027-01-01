import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { closeBrowser, openBrowser } from "../testing";
import { type Field, type Login, LoginForm, type Values } from "./LoginForm";

/** What `Steps` got last. */
let shown: Values;

const login: Login = {
  fields: [
    { name: "handle", label: "Handle", kind: "text" },
    { name: "server", label: "Server", kind: "address", isOptional: true },
    { name: "id", label: "Key ID", kind: "secret" },
    { name: "key", label: "Key", kind: "secret" },
  ],
  Steps: ({ values }) => {
    shown = values;
    return <p>How to get them</p>;
  },
};

const submitted = vi.fn(async (_: Values, _signal: AbortSignal) => {});
const field = (name: string) => screen.getByLabelText<HTMLInputElement>(name);

function open(known?: object) {
  render(<LoginForm login={login} known={known} onSubmit={submitted} onCancel={() => {}} />);
}

beforeEach(() => {
  openBrowser();
  submitted.mockReset();
});
afterEach(closeBrowser);

test("sends what was entered, without the optional fields that are empty", async () => {
  open();
  await userEvent.type(field("Handle"), " acme ");
  await userEvent.type(field("Key ID"), "1");
  await userEvent.type(field("Key"), "secret");
  await userEvent.click(screen.getByRole("button", { name: "Connect" }));
  expect(submitted.mock.lastCall?.[0]).toEqual({ handle: "acme", id: "1", key: "secret" });
  expect([field("Handle"), field("Server (optional)")].map(({ required }) => required)).toEqual([
    true,
    false,
  ]);
  await userEvent.type(field("Server (optional)"), "example.social{Enter}");
  const server = "example.social";
  expect(submitted.mock.lastCall?.[0]).toEqual({ handle: "acme", server, id: "1", key: "secret" });
});

test("explains the secrets once, and keeps them out of the page", async () => {
  open();
  await userEvent.type(field("Handle"), "acme");
  await userEvent.type(field("Key ID"), "1");
  await userEvent.type(field("Key"), "secret");
  const steps = screen.getByText("How to get them");
  expect(steps.previousElementSibling?.contains(field("Server (optional)"))).toBe(true);
  expect(steps.nextElementSibling?.contains(field("Key ID"))).toBe(true);
  expect(shown).toEqual({ handle: "acme" });
  for (const secret of ["Key ID", "Key"].map(field)) {
    expect(secret.type).toBe("password");
    expect(secret.getAttribute("value")).toBeNull();
  }
  expect(screen.getAllByText("It stays on your server, and no browser gets it back.")).toHaveLength(
    2,
  );
});

test("only the secrets have to be entered again", async () => {
  open({ channel: "7", handle: "acme", server: "https://example.social/", key: "never sent" });
  expect(["Handle", "Server (optional)", "Key ID", "Key"].map((name) => field(name).value)).toEqual(
    ["acme", "https://example.social/", "", ""],
  );
  expect(shown).toEqual({ handle: "acme", server: "https://example.social/" });
});

test("nothing can be changed while the server tries it, and the focus stays", async () => {
  let refuse = (_: Error) => {};
  submitted.mockImplementation(() => new Promise((_, reject) => (refuse = reject)));
  const scroll = vi.spyOn(Element.prototype, "scrollIntoView");
  open({ handle: "acme" });
  await userEvent.type(field("Key ID"), "1");
  await userEvent.type(field("Key"), "wrong{Enter}");
  await screen.findByText("Trying it…");
  await userEvent.type(field("Key"), "more");
  await userEvent.type(field("Handle"), "more");
  expect([field("Handle").value, field("Key").value]).toEqual(["acme", "wrong"]);
  field("Key").focus();
  expect(scroll).not.toHaveBeenCalled();
  refuse(new Error("It does not work."));
  const error = await screen.findByText("It does not work.");
  expect(document.activeElement).toBe(field("Key"));
  // It can be below the screen.
  expect(scroll.mock.contexts).toEqual([error]);
  await userEvent.type(field("Key"), "!");
  expect(field("Key").value).toBe("wrong!");
});

test("an error that comes late does not move the page while the user writes somewhere else", async () => {
  let refuse = (_: Error) => {};
  submitted.mockImplementation(() => new Promise((_, reject) => (refuse = reject)));
  const scroll = vi.spyOn(Element.prototype, "scrollIntoView");
  open({ handle: "acme" });
  render(<input aria-label="Elsewhere" />);
  await userEvent.type(field("Key ID"), "1");
  await userEvent.type(field("Key"), "wrong{Enter}");
  await userEvent.type(field("Elsewhere"), "Hello");
  refuse(new Error("It does not work."));
  await screen.findByText("It does not work.");
  expect(scroll).not.toHaveBeenCalled();
});

test("an error comes into view after a click in Safari, where nothing has the focus then", async () => {
  submitted.mockImplementation(async () => {
    (document.activeElement as HTMLElement).blur();
    throw new Error("It does not work.");
  });
  const scroll = vi.spyOn(Element.prototype, "scrollIntoView");
  open({ handle: "acme" });
  await userEvent.type(field("Key ID"), "1");
  await userEvent.type(field("Key"), "wrong");
  await userEvent.click(screen.getByRole("button", { name: "Connect" }));
  const error = await screen.findByText("It does not work.");
  expect(document.activeElement).toBe(document.body);
  expect(scroll.mock.contexts).toEqual([error]);
});

test("an error goes away as soon as something else is in the form", async () => {
  const chat: Field = {
    name: "chat",
    label: "Chat",
    kind: "text",
    search: {
      label: "Find it",
      nothing: "",
      more: "",
      find: async () => ({ choices: [{ value: "7", name: "News", detail: "" }], isAll: true }),
    },
  };
  submitted.mockRejectedValue(new Error("It does not work."));
  const fields = [...login.fields, chat];
  render(<LoginForm login={{ ...login, fields }} onSubmit={submitted} onCancel={() => {}} />);
  for (const name of ["Handle", "Key ID", "Key", "Chat"]) {
    await userEvent.type(field(name), "1");
  }
  const fail = async () => {
    await userEvent.click(screen.getByRole("button", { name: "Connect" }));
    return screen.findByText("It does not work.");
  };
  for (const name of ["Handle", "Key"]) {
    const error = await fail();
    await userEvent.type(field(name), "2");
    expect(error.textContent).toBe("");
  }
  const error = await fail();
  await userEvent.click(screen.getByRole("button", { name: "Find it" }));
  await userEvent.click(await screen.findByRole("radio", { name: "News" }));
  expect(error.textContent).toBe("");
});
