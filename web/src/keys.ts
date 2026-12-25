/** The keys that do something, for the two places that tell about them. */
export const KEYS: [title: string, keys: [key: string, what: string][]][] = [
  [
    "Everywhere",
    [
      ["Ctrl K or /", "Find a camera, page, time or event"],
      ["1 to 99", "Show the camera with this number"],
      ["Esc", "Back to the page before"],
      ["?", "Show these keys"],
    ],
  ],
  [
    "Camera",
    [
      ["Space", "Pause or play"],
      ["← →", "10 seconds back or forward"],
      [", .", "One picture back or forward"],
      ["P N", "Previous and next event"],
      ["A", "Search a part of the picture"],
      ["G", "Go to a day and time"],
      ["L", "Go to live"],
      ["Z + −", "Look closer and back"],
      ["F", "Full screen"],
      ["M", "Sound on or off"],
      ["E", "All events of this camera"],
      ["B", "Bookmark this moment"],
      ["S", "Save video or picture"],
      ["I O", "Start and end of what is saved"],
    ],
  ],
  [
    "Side by side",
    [
      ["Space ← →", "Pause or play, 10 seconds back or forward"],
      ["E", "Play only events"],
      ["T", "The camera on which something happens is large"],
      ["S", "Save the same part from all of them"],
    ],
  ],
];
