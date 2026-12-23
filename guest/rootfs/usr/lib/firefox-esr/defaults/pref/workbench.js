// Guest browser defaults: fewer background requests and less repainting.
pref("network.captive-portal-service.enabled", false);
pref("network.connectivity-service.enabled", false);
pref("network.trr.mode", 5);
pref("media.peerconnection.enabled", false);
pref("general.smoothScroll", false);
pref("toolkit.cosmeticAnimations.enabled", false);
pref("ui.prefersReducedMotion", 1);
pref("browser.aboutConfig.showWarning", false);
pref("browser.tabs.firefox-view", false);
pref("browser.sessionstore.resume_from_crash", true);
// Stop ends the browser at once, which is not a crash worth asking about.
pref("browser.sessionstore.max_resumed_crashes", 1000);
pref("browser.shell.checkDefaultBrowser", false);
pref("datareporting.policy.dataSubmissionEnabled", false);
pref("dom.ipc.processCount", 3);
pref("ui.systemUsesDarkTheme", 1);
// The browser's own frame is dark, but sites keep their usual light colours.
pref("layout.css.prefers-color-scheme.content-override", 1);
