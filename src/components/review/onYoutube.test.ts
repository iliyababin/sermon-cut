import { describe, expect, it } from "vitest";
import { differsFromYoutube, sentThumbnail, updateNotice, UPDATED_WITH_THUMBNAIL } from "./onYoutube";

const wanted = { title: "T", description: "D", thumbnail: { source: "a.jpg", render_key: "k1" } };
const on = { title: "T", description: "D", thumbnail: { source: "a.jpg", render_key: "k1" } };

describe("sentThumbnail", () => {
  it("is the render when it was made with the current key, else the plain image", () => {
    expect(sentThumbnail("a.jpg", { "a.jpg": "k1" }, { "a.jpg": { key: "k1" } })).toEqual({ source: "a.jpg", render_key: "k1" });
    expect(sentThumbnail("a.jpg", { "a.jpg": "k2" }, { "a.jpg": { key: "k1" } })).toEqual({ source: "a.jpg", render_key: null });
    expect(sentThumbnail("a.jpg", { "a.jpg": "k1" }, {})).toEqual({ source: "a.jpg", render_key: null });
    expect(sentThumbnail(null, {}, {})).toBeNull();
  });
});

describe("differsFromYoutube", () => {
  it("is the same when YouTube has exactly this", () => {
    expect(differsFromYoutube(on, wanted)).toEqual({ thumbnail: false, metadata: false });
  });

  it("notices another option, another render, or the plain image instead", () => {
    expect(differsFromYoutube(on, { ...wanted, thumbnail: { source: "b.jpg", render_key: "k1" } }).thumbnail).toBe(true);
    expect(differsFromYoutube(on, { ...wanted, thumbnail: { source: "a.jpg", render_key: "k2" } }).thumbnail).toBe(true);
    expect(differsFromYoutube(on, { ...wanted, thumbnail: { source: "a.jpg", render_key: null } }).thumbnail).toBe(true);
    expect(differsFromYoutube({ ...on, thumbnail: { source: "a.jpg" } }, { ...wanted, thumbnail: { source: "a.jpg", render_key: null } }))
      .toEqual({ thumbnail: false, metadata: false });
  });

  it("notices a new title or description", () => {
    expect(differsFromYoutube(on, { ...wanted, title: "U" })).toEqual({ thumbnail: false, metadata: true });
    expect(differsFromYoutube(on, { ...wanted, description: "E" })).toEqual({ thumbnail: false, metadata: true });
  });

  it("counts what isn't known as different", () => {
    expect(differsFromYoutube(undefined, wanted)).toEqual({ thumbnail: true, metadata: true });
    expect(differsFromYoutube({}, wanted)).toEqual({ thumbnail: true, metadata: true });
    // The thumbnail failed at upload: only it is unknown.
    expect(differsFromYoutube({ title: "T", description: "D", thumbnail: null }, wanted)).toEqual({ thumbnail: true, metadata: false });
    expect(differsFromYoutube({ title: "T", thumbnail: on.thumbnail }, wanted)).toEqual({ thumbnail: false, metadata: true });
  });

  it("has no thumbnail to send without an option", () => {
    expect(differsFromYoutube(on, { ...wanted, thumbnail: null }).thumbnail).toBe(false);
  });
});

describe("updateNotice", () => {
  it("says what was updated, and what wasn't", () => {
    const r = { thumbnail_updated: true, metadata_updated: true, error: null, upload: null };
    expect(updateNotice(r)).toEqual({ ok: true, text: UPDATED_WITH_THUMBNAIL });
    expect(updateNotice({ ...r, thumbnail_updated: false })).toEqual({ ok: true, text: "Updated on YouTube." });
    const partial = updateNotice({ ...r, metadata_updated: false, error: "The title and description weren't updated. Try again." });
    expect(partial.ok).toBe(false);
    expect(partial.text).toBe(
      "The thumbnail is updated on YouTube (it can take a few minutes to show). The title and description weren't updated. Try again."
    );
    const other = updateNotice({ ...r, thumbnail_updated: false, error: "The thumbnail wasn't updated. No." });
    expect(other.text).toBe("The title and description are updated on YouTube. The thumbnail wasn't updated. No.");
  });
});
