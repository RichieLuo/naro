// A separate extension window stays open while the user answers a CLI approval in Naro.
chrome.action.onClicked.addListener((tab) => {
  if (!Number.isInteger(tab.id)) return;
  void chrome.windows.create({
    url: chrome.runtime.getURL("popup.html?tab=" + tab.id),
    type: "popup",
    width: 460,
    height: 440,
  });
});
