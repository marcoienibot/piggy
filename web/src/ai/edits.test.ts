// @vitest-environment node
import { expect, test } from "vitest";
import { apply, corrections, type Edit, follow, inverse, touchesSpecial } from "./edits";

/** Shows edits as `[old|new]` in their text. */
function show(text: string, edits: Edit[]) {
  const shown = edits.map((edit) => ({ ...edit, added: `[${edit.removed}|${edit.added}]` }));
  return apply(text, shown);
}

const suggest = (from: string, to: string) => show(from, corrections(from, to));

test("every correction is one edit", () => {
  expect(suggest("Teh cat sat on a apple", "The cat sat on an apple")).toBe(
    "[Teh|The] cat sat on [a|an] apple",
  );
  expect(suggest("He dont know", "He doesn't know")).toBe("He [dont|doesn't] know");
  expect(suggest("Hello world how are you", "Hello, world! How are you?")).toBe(
    "Hello[|,] world[ how|! How] are you[|?]",
  );
  expect(suggest("me and him goes to school", "He and I go to school")).toBe(
    "[me|He] and [him goes|I go] to school",
  );
});

test("a sentence that was written anew is one edit, not one for every word", () => {
  const from = "The meeting was organised by me and it was attended by lots of people.";
  const to = "I organised the meeting, and lots of people came.";
  expect(corrections(from, to).length).toBeLessThanOrEqual(3);
  expect(apply(from, corrections(from, to))).toBe(to);
});

test("links, mentions and hashtags change as a whole", () => {
  expect(suggest("See https://example.com/a?b=1.", "See https://example.com/a?b=2.")).toBe(
    "See [https://example.com/a?b=1|https://example.com/a?b=2].",
  );
  expect(suggest("Hi @tom.smith and @tom@social.example!", "Hi @tom and @tom!")).toBe(
    "Hi [@tom.smith|@tom] and [@tom@social.example|@tom]!",
  );
  // Somebody in the address book.
  expect(suggest("Hi @{Alice Rossi}, hello", "Hi @{Alice Russo}, hello!")).toBe(
    "Hi [@{Alice Rossi}|@{Alice Russo}], hello[|!]",
  );
  expect(suggest("#open_source rocks", "#opensource rocks")).toBe(
    "[#open_source|#opensource] rocks",
  );
  for (const [from, to] of [
    ["HTTPS://EXAMPLE.COM/abc", "HTTPS://EXAMPLE.COM/abd"],
    ["www.example.com/demo", "www.example.com/demos"],
    ["shop.example/b", "shop.example/c"],
    ["example.com/", "example.org/"],
    ["example.com:8080/a", "example.com:8080/b"],
    ["https://example.com/Pig_(film_(2008))", "https://example.com/Pig_(film_(2009))"],
    ["#नमस्ते", "#नमस्ता"],
    ["example.рф/a", "example.рф/b"],
    ["example.xn--p1ai/a", "example.xn--p1ai/b"],
    ["https://example.भारत/a", "https://example.भारत/b"],
    ["@tom@cafe\u0301.social", "@tom@cafe\u0301.example"],
    ["https://example.com/Pig_(animal)", "https://example.com/Pig_(animal"],
  ] as const) {
    expect(suggest(`See ${from}.`, `See ${to}.`)).toBe(`See [${from}|${to}].`);
    expect(corrections(from, to).every(touchesSpecial)).toBe(true);
  }
  // A typo next to a link can be corrected without changing the link.
  expect(suggest("Se https://example.com/a", "See https://example.com/b")).toBe(
    "[Se|See] [https://example.com/a|https://example.com/b]",
  );
  // Nor is an emoji before a link a part of it.
  expect(suggest("➡️example.com/a", "➡️ example.com/a")).toBe("➡️[| ]example.com/a");
  // The new link and the old one are one edit, although the diff finds the same space between them.
  expect(suggest("Go: https://example.com/a now", "Go:\n\nhttps://example.com/b now")).toBe(
    "Go:[ https://example.com/a|\n\nhttps://example.com/b] now",
  );
  // Two that were replaced are two edits.
  expect(suggest("#rome #berlin", "#roma #berlino")).toBe("[#rome|#roma] [#berlin|#berlino]");
  // The last one is not a part of the link.
  expect(suggest("(https://example.com/a)", "(https://example.com/b)")).toBe(
    "([https://example.com/a|https://example.com/b])",
  );
  const [link] = corrections("https://example.com/a", "https://example.com/b");
  const [word] = corrections("a https://example.com", "b https://example.com");
  expect(link && touchesSpecial(link)).toBe(true);
  expect(word && touchesSpecial(word)).toBe(false);
});

test("a changed line break is an edit, and edits do not reach over the others", () => {
  expect(suggest("One\nTwo", "One Two")).toBe("One[\n| ]Two");
  expect(suggest("One\nTwo", "One\n\nTwo")).toBe("One\n[|\n]Two");
  expect(suggest("a\nb\nc", "x\ny\nz")).toBe("[a|x]\n[b|y]\n[c|z]");
});

test("the space around an edit is not a part of it", () => {
  const [from, to] = ["in the shop everyday from 7 am", "in the shop every day from 7 am"];
  expect(corrections(from, to)).toEqual([{ at: 12, removed: "everyday", added: "every day" }]);
  expect(corrections(to, from)).toEqual([{ at: 12, removed: "every day", added: "everyday" }]);
});

test("an edit can be about nothing but space", () => {
  expect(suggest("One  two", "One two")).toBe("One[  | ]two");
  expect(suggest("One two", "One  two")).toBe("One[ |  ]two");
  expect(suggest("One\n  two", "One\n    two")).toBe("One\n[  |    ]two");
  expect(suggest("One  \ntwo", "One\ntwo")).toBe("One[  |]\ntwo");
  expect(suggest("One two", "One\u00a0two")).toBe("One[ |\u00a0]two");
  expect(suggest("One .Two", "One. Two")).toBe("One[ .|. ]Two");
  expect(suggest("  One", "One")).toBe("[  |]One");
});

test("emoji stay in one piece", () => {
  expect(suggest("👨‍👩‍👧 at home", "👩‍👧 at home")).toBe("[👨‍👩‍👧|👩‍👧] at home");
});

test("the edits give the new text, and their inverse the old one", () => {
  const texts = [
    "",
    "Hello",
    "Hello  world\n\nThis is @piggy: https://example.com #fun",
    "Hi world\nThis was @piggy: http://example.com #fun!\n",
    " Helloworld \nThis  is@piggy:https://example.com  # fun\n\n",
    "これはペンです。",
  ];
  for (const from of texts) {
    for (const to of texts) {
      const edits = corrections(from, to);
      expect(apply(from, edits)).toBe(to);
      expect(apply(to, inverse(edits))).toBe(from);
      expect(edits.filter(({ removed, added }) => removed === added)).toEqual([]);
    }
  }
});

test("a very long text that has nothing in common with the old one is one edit", () => {
  const text = (word: string) =>
    Array.from({ length: 5_000 }, (_, index) => `${word}${index}`).join(" ");
  expect(corrections(text("a"), text("b"))).toHaveLength(1);
  // One very long word must not take long either. This counts the time of this process only, so that it does not
  // matter what else the computer does.
  const start = process.cpuUsage();
  const spent = () => {
    const { user, system } = process.cpuUsage(start);
    return (user + system) / 1_000;
  };
  expect(corrections("a".repeat(100_000), "a.".repeat(50_000))).toHaveLength(1);
  expect(spent()).toBeLessThan(1_000);
  // Nor many parentheses that are never closed.
  const open = `https://example.com/${"(a".repeat(50_000)}`;
  expect(corrections(open, `${open}b`).length).toBeGreaterThan(0);
  expect(spent()).toBeLessThan(2_000);
  // Nor Thai, which has no spaces, but marks above and below its letters.
  const thai = `${"ที่นี่มีน้ำ".repeat(1_000)} teh `.repeat(5);
  const edits = corrections(thai, thai.replaceAll("teh", "the"));
  expect(follow(edits, thai, `${thai}x`)).toHaveLength(5);
  expect(spent()).toBeLessThan(3_000);
  // More words than a function can have arguments.
  const long = `${"a ".repeat(100_000)}@piggy`;
  expect(corrections("a", long)).toHaveLength(1);
}, 60_000);

test("edits follow the words around them, and give way to newer words", () => {
  const from = "Teh cat sat on teh mat";
  const edits = corrections(from, "The cat sat on the mat");
  const after = (to: string) => show(to, follow(edits, from, to));
  expect(after("Look! Teh cat sat on teh mat")).toBe("Look! [Teh|The] cat sat on [teh|the] mat");
  expect(after("Teh big cat sat on teh mat")).toBe("[Teh|The] big cat sat on [teh|the] mat");
  expect(after("The cat sat on teh mat")).toBe("The cat sat on [teh|the] mat");
  expect(after("Tehs cat sat on teh mat")).toBe("Tehs cat sat on [teh|the] mat");
  expect(after("Teh cat sat")).toBe("[Teh|The] cat sat");
  expect(after("")).toBe("");
});

test("of two texts that are added in the same place the newer one wins", () => {
  const edits = corrections("Hello", "Hello!");
  expect(follow(edits, "Hello", "Hello world")).toEqual([]);
  expect(follow(edits, "Hello", "Hello?")).toEqual([]);
  // Also where words were removed: they are not added to a text that was written anew.
  const removal = corrections("One\nTwo", "One");
  expect(follow(inverse(removal), "One", "A new text")).toEqual([]);
  expect(follow(inverse(removal), "One", "No. One")).toEqual([{ ...inverse(removal)[0], at: 7 }]);
});

test("an edit goes when its words become a part of a link", () => {
  const from = "See /shop/teh and teh cat";
  const edits = corrections(from, "See /shop/the and the cat");
  const to = "See https://example.com/shop/teh and teh cat";
  expect(edits).toHaveLength(2);
  expect(show(to, follow(edits, from, to))).toBe(
    "See https://example.com/shop/teh and [teh|the] cat",
  );
  // Also when they are next to it.
  const how = corrections("Read the how to guide", "Read the how-to guide");
  const now = "Read the https://example.com/how to guide";
  expect(follow(how, "Read the how to guide", now)).toEqual([]);
  const next = "Read https://example.com the how to guide";
  expect(show(next, follow(how, "Read the how to guide", next))).toContain("how[ |-]to");
  // An edit of the whole link stays.
  const links = corrections("https://example.com/a", "https://example.com/b");
  expect(follow(links, "https://example.com/a", "https://example.com/a now")).toEqual(links);
});

test("an edit goes when its words become a part of a name from the address book", () => {
  const from = "Hi @{Alcie Rossi, look at teh cat";
  const edits = corrections(from, "Hi @{Alice Rossi, look at the cat");
  expect(edits).toHaveLength(2);
  const to = "Hi @{Alcie Rossi}, look at teh cat";
  expect(show(to, follow(edits, from, to))).toBe("Hi @{Alcie Rossi}, look at [teh|the] cat");
  // An edit of the whole name stays.
  const names = corrections("Hi @{Alcie Rossi}", "Hi @{Alice Rossi}");
  expect(follow(names, "Hi @{Alcie Rossi}", "Hi @{Alcie Rossi} now")).toEqual(names);
});

test("an edit does not move to the same words in another place", () => {
  const lines = ["Call @bob on Monday.", "Call @bob on Tuesday.", "Call @bob on Friday."];
  const from = lines.join("\n");
  const at = (line: number): Edit => ({
    at: from.indexOf(lines[line] as string) + 5,
    removed: "@bob",
    added: "@ann",
  });
  const after = (line: number, to: string) => show(to, follow([at(line)], from, to));
  const [monday, tuesday, friday] = lines;
  for (const line of [0, 1]) {
    expect(after(line, `${tuesday}\n${friday}`)).toBe(`${tuesday}\n${friday}`);
  }
  expect(after(2, `${tuesday}\n${friday}`)).toBe(`${tuesday}\nCall [@bob|@ann] on Friday.`);
  expect(after(0, `${monday}\n${friday}`)).toBe(`Call [@bob|@ann] on Monday.\n${friday}`);
});

test("an edit stays at its own words after any change", () => {
  // Much of it is there twice, so that a change can look like another one.
  const from = "ab a ba ab";
  const edits = [0, 1, 2].flatMap((length) =>
    Array.from({ length: from.length - length + 1 }, (_, at) => ({
      at,
      removed: from.slice(at, at + length),
      added: "x",
    })),
  );
  let followed = 0;
  for (let start = 0; start <= from.length; start++) {
    for (let end = start; end <= from.length; end++) {
      const old = from.slice(start, end);
      for (const added of ["", "a", " ", "b a", "ab a"]) {
        if (added[0] === old[0] || added.at(-1) === old.at(-1)) {
          // Nothing changed, or some of it is what it was before, which nobody can see.
          continue;
        }
        const to = from.slice(0, start) + added + from.slice(end);
        for (const edit of edits) {
          const [after] = follow([edit], from, to);
          if (after) {
            followed++;
            const isBefore = edit.at + edit.removed.length <= start;
            expect(isBefore || edit.at >= end).toBe(true);
            expect(after.at).toBe(isBefore ? edit.at : edit.at + to.length - from.length);
          }
        }
      }
    }
  }
  expect(followed).toBeGreaterThan(1_000);
});
