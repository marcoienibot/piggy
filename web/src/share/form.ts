/** As many bytes as are in memory at the same time. */
const CHUNK = 2 ** 22;
/** More than the name and the type of a file need. */
const MAX_HEAD = 2 ** 16;
/** More bytes than a text can have characters that fits into a post. */
const MAX_TEXT_BYTES = 2 ** 20;
/** More than a post can have. Another website can send a form with millions of parts. */
const MAX_PARTS = 200;

/**
 * Reads a form that the browser sent, like `formData()` does. But that needs as much memory as the files have bytes, and
 * a phone may not have it for a video. Here, a file is only a part of `body`, which the browser keeps on its disk.
 */
export async function readForm(body: Blob, type: string): Promise<FormData> {
  const form = new FormData();
  const boundary = /boundary="?([^";]+)/i.exec(type)?.[1];
  if (!boundary) {
    return form;
  }
  const border = `\r\n--${boundary}`;
  // The first border is at the start, without a line break before it.
  const lines = new Blob(["\r\n", body]);
  const borders = await placesOf(border, lines, MAX_PARTS + 1);
  for (const [index, end] of borders.slice(1).entries()) {
    const part = lines.slice((borders[index] ?? 0) + border.length, end);
    const [headEnd] = await placesOf("\r\n\r\n", part.slice(0, MAX_HEAD), 1);
    if (headEnd === undefined) {
      continue;
    }
    const head = await part.slice(0, headEnd).text();
    const content = part.slice(headEnd + 4);
    const name = readValue(head, "name");
    const fileName = readValue(head, "filename");
    if (name && fileName === undefined) {
      form.append(name, await content.slice(0, MAX_TEXT_BYTES).text());
    } else if (name && fileName) {
      const type = /^content-type: *([^\s;]+)/im.exec(head)?.[1]?.toLowerCase();
      form.append(name, new File([content], fileName, { type }));
    }
  }
  return form;
}

/** Where a text starts that has only simple characters, in bytes. Not more than the first `max` places. */
async function placesOf(text: string, body: Blob, max: number): Promise<number[]> {
  const places: number[] = [];
  // One character for each byte, whatever it is.
  const decoder = new TextDecoder("latin1");
  for (let start = 0; start < body.size && places.length < max; start += CHUNK) {
    // With the start of the next one, because the text can be on the border of two.
    const chunk = body.slice(start, start + CHUNK + text.length - 1);
    const characters = decoder.decode(await chunk.arrayBuffer());
    for (let at = characters.indexOf(text); at >= 0; at = characters.indexOf(text, at + 1)) {
      places.push(start + at);
    }
  }
  return places.slice(0, max);
}

function readValue(head: string, name: string) {
  const value = new RegExp(`^content-disposition:.*; ${name}="([^"]*)"`, "im").exec(head)?.[1];
  // Browsers only write these three in another way.
  return value?.replaceAll("%22", '"').replaceAll("%0D", "\r").replaceAll("%0A", "\n");
}
