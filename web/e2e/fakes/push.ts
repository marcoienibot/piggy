import {
  createDecipheriv,
  createECDH,
  createPublicKey,
  hkdfSync,
  randomBytes,
  verify,
} from "node:crypto";
import { type Answer, Fake, type Request } from "./server.ts";

/**
 * The push service of a browser (RFC 8030), which takes messages only from the Piggy that the browser asked for them
 * (RFC 8292). It also has the keys of the browser, so it can read what only the browser can read (RFC 8291).
 */
export class FakePush extends Fake {
  /** What the browser got. */
  readonly messages: unknown[] = [];
  /** The browser does not want messages any more. */
  isGone = false;
  /** The key of Piggy. */
  #sender = "";
  readonly #key = createECDH("prime256v1");
  readonly #secret = randomBytes(16);

  /** What the browser makes for the key of a Piggy, as it comes out of `toJSON()`. */
  subscribe(sender: string) {
    this.#sender = sender;
    const p256dh = this.#key.generateKeys("base64url");
    const keys = { p256dh, auth: this.#secret.toString("base64url") };
    return { endpoint: `${this.url}/push/phone`, expirationTime: null, keys };
  }

  protected async handle({ method, url, headers, body }: Request): Promise<Answer> {
    if (method !== "POST" || url.pathname !== "/push/phone" || this.isGone) {
      return { status: 410 };
    }
    if (!this.#isFromPiggy(headers.authorization ?? "")) {
      return { status: 403 };
    }
    if (headers["content-encoding"] !== "aes128gcm" || !(Number(headers.ttl) >= 0)) {
      return { status: 400 };
    }
    this.messages.push(JSON.parse(this.#read(body)));
    return { status: 201 };
  }

  #isFromPiggy(authorization: string) {
    const [, signed = "", signature = "", key = ""] =
      /^vapid t=([\w-]+\.[\w-]+)\.([\w-]+), k=([\w-]+)$/.exec(authorization) ?? [];
    if (key !== this.#sender) {
      return false;
    }
    const point = Buffer.from(key, "base64url");
    const [x, y] = [point.subarray(1, 33), point.subarray(33)];
    const jwk = { kty: "EC", crv: "P-256", x: x.toString("base64url"), y: y.toString("base64url") };
    const claims = JSON.parse(Buffer.from(signed.split(".")[1] ?? "", "base64url").toString());
    const lifetime = claims.exp - Date.now() / 1000;
    return (
      claims.aud === this.url &&
      claims.sub.startsWith("https://") &&
      lifetime > 0 &&
      lifetime <= 24 * 60 * 60 &&
      verify(
        "sha256",
        Buffer.from(signed),
        { key: createPublicKey({ key: jwk, format: "jwk" }), dsaEncoding: "ieee-p1363" },
        Buffer.from(signature, "base64url"),
      )
    );
  }

  #read(body: Buffer) {
    const [salt, sender] = [body.subarray(0, 16), body.subarray(21, 86)];
    const info = Buffer.concat([Buffer.from("WebPush: info\0"), this.#key.getPublicKey(), sender]);
    const shared = derive(this.#key.computeSecret(sender), this.#secret, info, 32);
    const key = derive(shared, salt, "Content-Encoding: aes128gcm\0", 16);
    const nonce = derive(shared, salt, "Content-Encoding: nonce\0", 12);
    const decipher = createDecipheriv("aes-128-gcm", key, nonce);
    decipher.setAuthTag(body.subarray(-16));
    const record = Buffer.concat([decipher.update(body.subarray(86, -16)), decipher.final()]);
    // The last byte marks the end.
    return record.subarray(0, -1).toString();
  }
}

function derive(secret: Buffer, salt: Buffer, info: string | Buffer, length: number) {
  return Buffer.from(hkdfSync("sha256", secret, salt, info, length));
}
