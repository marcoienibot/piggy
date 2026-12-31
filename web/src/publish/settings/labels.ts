/** The labels of the catalog are made for sentences such as "Set the choice to allow duets". */
const LABELS: Record<string, string> = {
  ai_disclosure_level: "How much of it AI wrote",
  "linkAttachment.url": "Link preview",
  "detailsEvent.isFullDayEvent": "All-day event",
  autoAddMusic: "Add music",
  brand_content_toggle: "Paid partnership",
  brand_organic_toggle: "Promotes your own business",
  callToActionUrl: "Link of the button",
  comment: "Allow comments",
  disable_link_preview: "No link preview",
  disable_notification: "Send it without a sound",
  duet: "Allow duets",
  has_spoiler: "Hide images and videos until somebody taps them",
  is_trial_reel: "Trial reel",
  isBrandedContent: "Paid partnership",
  isBrandOrganic: "Promotes your own business",
  madeForKids: "Made for kids",
  made_with_ai: "Made with AI",
  post_as_images_carousel: "Show the images as a carousel",
  replies: "Who can reply",
  selfDeclaredMadeForKids: "Made for kids",
  sensitive: "Sensitive media",
  shouldShareToFeed: "Also show it in the feed",
  stitch: "Allow stitches",
  video_made_with_ai: "Made with AI",
  who_can_reply_post: "Who can reply",
};

export function labelOf(path: string, label: string) {
  return LABELS[path] ?? label.replace(/^./, (first) => first.toUpperCase());
}

/** https://developers.google.com/youtube/v3/docs/videoCategories */
const YOUTUBE_CATEGORIES: Record<string, string> = {
  1: "Film & Animation",
  2: "Autos & Vehicles",
  10: "Music",
  15: "Pets & Animals",
  17: "Sports",
  19: "Travel & Events",
  20: "Gaming",
  22: "People & Blogs",
  23: "Comedy",
  24: "Entertainment",
  25: "News & Politics",
  26: "Howto & Style",
  27: "Education",
  28: "Science & Technology",
  29: "Nonprofits & Activism",
};

/** Who can reply on Bluesky. */
const REPLIES: Record<string, string> = {
  followers: "Your followers",
  following: "People you follow",
  mentioned: "People you mention",
};

const CHOICES: Record<string, string> = {
  DIRECT_POST: "Publish it",
  fully_autonomous: "All of it",
  no_ai: "Nothing",
  not_disclosed: "I do not want to say",
  SELF_ONLY: "Only me",
  self: "Text",
  some_ai: "Some of it, or it helped",
  SS_PERFORMANCE: "By how well it does",
  UPLOAD: "Send it to the TikTok app, to finish it there",
  whats_new: "What’s new",
};

/** "PUBLIC_TO_EVERYONE" and "regularVideo" are not for people. */
export function readable(value: string, path: string) {
  const names = { categoryId: YOUTUBE_CATEGORIES, replies: REPLIES }[path] ?? CHOICES;
  const words = value
    .replace(/([a-z])([A-Z])/g, "$1 $2")
    .replaceAll("_", " ")
    .toLowerCase();
  return names[value] ?? words.replace(/^./, (first) => first.toUpperCase());
}
