(() => {
  if (window.__teamsRsInstalled) return;
  window.__teamsRsInstalled = true;

  const emit = (payload) => {
    if (typeof window.__teamsRsEmit === "function") {
      try {
        window.__teamsRsEmit(JSON.stringify(payload));
      } catch (_) {}
    }
  };

  const isTeamsHost = () => {
    const h = location.hostname || "";
    return (
      h.endsWith("teams.cloud.microsoft") ||
      h.endsWith("teams.microsoft.com") ||
      h.endsWith("teams.live.com")
    );
  };

  // Inject optional user custom CSS once DOM is ready.
  const applyCustomCss = () => {
    const css = window.__teamsRsCustomCss;
    if (!css || document.getElementById("teams-rs-custom-css")) return;
    const style = document.createElement("style");
    style.id = "teams-rs-custom-css";
    style.textContent = css;
    (document.head || document.documentElement).appendChild(style);
  };

  const parseUnreadCount = (title) => {
    if (!title) return 0;
    const match = title.match(/^\((\d+)\+?\)\s*/);
    return match ? parseInt(match[1], 10) || 0 : 0;
  };

  const findMicButton = () =>
    document.querySelector(
      '[data-tid="microphone-button"], [data-tid="call-mute-button"], button[id="microphone-button"]'
    );

  const findCameraButton = () =>
    document.querySelector(
      '[data-tid="toggle-video"], [data-tid="video-button"], button[id="video-button"]'
    );

  const findHangupButton = () =>
    document.querySelector(
      '[data-tid="hangup-button"], [data-tid="call-hangup"], button[id="hangup-button"], [data-tid="leave-button"]'
    );

  const detectMeetingAndMute = () => {
    const hangup = findHangupButton();
    const mic = findMicButton();
    const callScreen = document.querySelector(
      '[data-tid="calling-screen"], [data-tid="call-duration"], [data-tid="calling-toolbar"]'
    );
    const inMeeting = Boolean(hangup || callScreen);
    let muted = false;
    if (mic) {
      const ariaChecked = mic.getAttribute("aria-checked");
      const ariaPressed = mic.getAttribute("aria-pressed");
      const label = (
        (mic.getAttribute("aria-label") || "") +
        " " +
        (mic.getAttribute("title") || "")
      ).toLowerCase();
      if (
        label.includes("unmute") ||
        label.includes("opphev demp") ||
        label.includes("slå på lyd") ||
        label.includes("turn mic on")
      ) {
        muted = true;
      } else if (
        label.includes("mute") ||
        label.includes("demp") ||
        label.includes("turn mic off")
      ) {
        muted = false;
      } else if (ariaChecked !== null) {
        muted = ariaChecked === "false";
      } else if (ariaPressed !== null) {
        muted = ariaPressed === "true";
      }
    }
    return { inMeeting, muted };
  };

  let lastUnread = -1;
  let lastInMeeting = null;
  let lastMuted = null;

  const pollState = () => {
    if (!isTeamsHost()) return;
    applyCustomCss();

    const unread = parseUnreadCount(document.title);
    if (unread !== lastUnread) {
      lastUnread = unread;
      emit({ type: "unread", count: unread });
    }

    const { inMeeting, muted } = detectMeetingAndMute();
    if (inMeeting !== lastInMeeting || muted !== lastMuted) {
      lastInMeeting = inMeeting;
      lastMuted = muted;
      emit({ type: "meeting", in_meeting: inMeeting, muted });
    }
  };

  const dispatchShortcut = (key, code) => {
    const ev = new KeyboardEvent("keydown", {
      key,
      code,
      ctrlKey: true,
      shiftKey: true,
      bubbles: true,
      cancelable: true,
    });
    document.dispatchEvent(ev);
  };

  window.__teamsRsAction = (action) => {
    if (action === "toggle-mute") {
      const btn = findMicButton();
      if (btn) {
        btn.click();
      } else {
        dispatchShortcut("M", "KeyM");
      }
      setTimeout(pollState, 150);
      return true;
    }
    if (action === "toggle-camera") {
      const btn = findCameraButton();
      if (btn) {
        btn.click();
      } else {
        dispatchShortcut("O", "KeyO");
      }
      return true;
    }
    if (action === "leave-call") {
      const btn = findHangupButton();
      if (btn) {
        btn.click();
        setTimeout(pollState, 250);
        return true;
      }
      return false;
    }
    return false;
  };

  // Optional native notification mirroring (forwarded to org.freedesktop.Notifications).
  if (window.__teamsRsMirrorNotifications && typeof window.Notification === "function") {
    const NativeNotification = window.Notification;
    const WrappedNotification = function (title, options) {
      try {
        emit({
          type: "notification",
          title: String(title || "Microsoft Teams"),
          body: String((options && options.body) || ""),
          tag: String((options && options.tag) || ""),
        });
      } catch (_) {}
      // Return a minimal Notification-compatible EventTarget stub so Teams does not double-notify.
      const stub = new EventTarget();
      stub.title = String(title || "");
      stub.body = String((options && options.body) || "");
      stub.close = () => {};
      return stub;
    };
    WrappedNotification.prototype = NativeNotification.prototype;
    Object.defineProperty(WrappedNotification, "permission", {
      get: () => "granted",
    });
    WrappedNotification.requestPermission = (cb) => {
      if (typeof cb === "function") cb("granted");
      return Promise.resolve("granted");
    };
    try {
      window.Notification = WrappedNotification;
    } catch (_) {}
  }

  const startObservers = () => {
    pollState();
    const titleEl = document.querySelector("title");
    if (titleEl) {
      new MutationObserver(pollState).observe(titleEl, {
        childList: true,
        characterData: true,
        subtree: true,
      });
    }
    // Lightweight fallback timer for React SPA title/call-bar replacements.
    setInterval(pollState, 2000);
    emit({ type: "ready", url: location.href });
  };

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", startObservers, { once: true });
  } else {
    startObservers();
  }
})();
