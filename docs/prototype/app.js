/* Raydesk High-Fidelity UX Prototype Controller
   Supports deterministic ?scene=<name> rendering for automated @2x Playwright screenshots + live interactive exploration. */

(function () {
  "use strict";

  var SCENES = [
    { id: "auth", title: "1/8 登录与注册 (Studio Auth)" },
    { id: "hub", title: "2/8 主控调度台 (我的设备)" },
    { id: "palette", title: "3/8 Ctrl+K 跨组织命令面板" },
    { id: "pairing", title: "4/8 引导式一次性配对码弹窗" },
    { id: "org", title: "5/8 组织与成员权限管理" },
    { id: "session-compact", title: "6/8 零边框会话 + 紧凑遥测胶囊 HUD" },
    { id: "session-expanded", title: "7/8 展开悬浮 HUD + 链路诊断 + 悬浮收件箱抽屉" },
    { id: "gpui-floating-host", title: "8/8 GPUI 被控机共享迷你浮窗与授权浮卡" }
  ];

  var DOCKS = ["top-center", "top-right", "bottom-center", "top-left"];
  var currentScene = "hub";

  var viewAuth = document.getElementById("view-auth");
  var viewHubShell = document.getElementById("view-hub-shell");
  var subviewDevices = document.getElementById("subview-devices");
  var subviewOrg = document.getElementById("subview-org");
  var navDevices = document.getElementById("nav-devices");
  var navOrg = document.getElementById("nav-org");
  var overlayPalette = document.getElementById("overlay-palette");
  var overlayPairing = document.getElementById("overlay-pairing");
  var viewSession = document.getElementById("view-session");
  var sessionHud = document.getElementById("session-hud");
  var btnExpandHud = document.getElementById("btn-expand-hud");
  var hudExpandedTools = document.getElementById("hud-expanded-tools");
  var btnToggleDiag = document.getElementById("btn-toggle-diag");
  var sessionDiagnostics = document.getElementById("session-diagnostics");
  var sessionDrawer = document.getElementById("session-drawer");
  var viewGpuiHost = document.getElementById("view-gpui-host");

  var switcher = document.getElementById("proto-switcher");
  var protoLabel = document.getElementById("proto-label");

  function findSceneIndex(id) {
    for (var i = 0; i < SCENES.length; i += 1) {
      if (SCENES[i].id === id) {
        return i;
      }
    }
    return -1;
  }

  function applyScene(sceneId, pushUrl) {
    var idx = findSceneIndex(sceneId);
    if (idx < 0) {
      idx = 1; // Default to 'hub'
    }
    currentScene = SCENES[idx].id;

    // Reset all top-level surfaces
    viewAuth.hidden = true;
    viewHubShell.hidden = true;
    subviewDevices.hidden = true;
    subviewOrg.hidden = true;
    overlayPalette.hidden = true;
    overlayPairing.hidden = true;
    viewSession.hidden = true;
    sessionDiagnostics.hidden = true;
    sessionDrawer.hidden = true;
    viewGpuiHost.hidden = true;

    if (currentScene === "auth") {
      viewAuth.hidden = false;
    } else if (currentScene === "hub" || currentScene === "palette" || currentScene === "pairing") {
      viewHubShell.hidden = false;
      subviewDevices.hidden = false;
      navDevices.setAttribute("aria-pressed", "true");
      navOrg.setAttribute("aria-pressed", "false");
      if (currentScene === "palette") {
        overlayPalette.hidden = false;
      } else if (currentScene === "pairing") {
        overlayPairing.hidden = false;
      }
    } else if (currentScene === "org") {
      viewHubShell.hidden = false;
      subviewOrg.hidden = false;
      navDevices.setAttribute("aria-pressed", "false");
      navOrg.setAttribute("aria-pressed", "true");
    } else if (currentScene === "session-compact") {
      viewSession.hidden = false;
      btnExpandHud.hidden = false;
      hudExpandedTools.hidden = true;
      btnToggleDiag.setAttribute("aria-expanded", "false");
    } else if (currentScene === "session-expanded") {
      viewSession.hidden = false;
      btnExpandHud.hidden = true;
      hudExpandedTools.hidden = false;
      btnToggleDiag.setAttribute("aria-expanded", "true");
      sessionDiagnostics.hidden = false;
      sessionDrawer.hidden = false;
    } else if (currentScene === "gpui-floating-host") {
      viewGpuiHost.hidden = false;
    }

    protoLabel.textContent = SCENES[idx].title;

    if (pushUrl && window.history && window.history.replaceState) {
      var params = new URLSearchParams(window.location.search);
      params.set("scene", currentScene);
      window.history.replaceState(null, "", "?" + params.toString());
    }
  }

  // Interactive navigation buttons
  document.addEventListener("click", function (e) {
    var target = e.target.closest("[data-goto]");
    if (target) {
      e.preventDefault();
      applyScene(target.getAttribute("data-goto"), true);
      return;
    }
  });

  // Login / Register tab toggle inside scene 'auth'
  var tabLogin = document.getElementById("tab-login");
  var tabRegister = document.getElementById("tab-register");
  var signupKeyGroup = document.getElementById("signup-key-group");
  var authHeading = document.getElementById("auth-heading");
  var authCta = document.getElementById("auth-cta");

  tabLogin.addEventListener("click", function () {
    tabLogin.setAttribute("aria-selected", "true");
    tabRegister.setAttribute("aria-selected", "false");
    signupKeyGroup.hidden = true;
    authHeading.textContent = "登录 Raydesk";
    authCta.textContent = "登录";
  });

  tabRegister.addEventListener("click", function () {
    tabLogin.setAttribute("aria-selected", "false");
    tabRegister.setAttribute("aria-selected", "true");
    signupKeyGroup.hidden = false;
    authHeading.textContent = "创建 Raydesk 账号";
    authCta.textContent = "创建账号";
  });

  document.getElementById("demo-auth-form").addEventListener("submit", function (e) {
    e.preventDefault();
    applyScene("hub", true);
  });

  // Magnetic 4-Dock HUD snap toggle (pure data-dock attribute, zero inline style!)
  document.getElementById("btn-cycle-dock").addEventListener("click", function () {
    var curr = sessionHud.getAttribute("data-dock") || "top-center";
    var nextIdx = (DOCKS.indexOf(curr) + 1) % DOCKS.length;
    sessionHud.setAttribute("data-dock", DOCKS[nextIdx]);
  });

  // Toggle diagnostics popover interactively inside session
  btnToggleDiag.addEventListener("click", function () {
    var open = !sessionDiagnostics.hidden;
    sessionDiagnostics.hidden = open;
    btnToggleDiag.setAttribute("aria-expanded", open ? "false" : "true");
  });

  // Toggle file drawer interactively inside session
  document.getElementById("btn-hud-files").addEventListener("click", function () {
    var open = !sessionDrawer.hidden;
    sessionDrawer.hidden = open;
    this.setAttribute("aria-expanded", open ? "false" : "true");
  });

  // Switcher controls & keyboard shortcuts (Ctrl+K, Esc, Left/Right arrows)
  document.getElementById("proto-prev").addEventListener("click", function () {
    var idx = (findSceneIndex(currentScene) - 1 + SCENES.length) % SCENES.length;
    applyScene(SCENES[idx].id, true);
  });

  document.getElementById("proto-next").addEventListener("click", function () {
    var idx = (findSceneIndex(currentScene) + 1) % SCENES.length;
    applyScene(SCENES[idx].id, true);
  });

  document.addEventListener("keydown", function (e) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      applyScene(currentScene === "palette" ? "hub" : "palette", true);
      return;
    }
    if (e.key === "Escape") {
      if (currentScene === "palette" || currentScene === "pairing") {
        applyScene("hub", true);
      } else if (currentScene === "session-expanded") {
        applyScene("session-compact", true);
      }
      return;
    }
    var tag = e.target && e.target.tagName;
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") {
      return;
    }
    if (e.key === "ArrowLeft") {
      var prev = (findSceneIndex(currentScene) - 1 + SCENES.length) % SCENES.length;
      applyScene(SCENES[prev].id, true);
    } else if (e.key === "ArrowRight") {
      var next = (findSceneIndex(currentScene) + 1) % SCENES.length;
      applyScene(SCENES[next].id, true);
    }
  });

  // Initial URL hydration & clean screenshot detection
  var params = new URLSearchParams(window.location.search);
  var requested = params.get("scene") || "auth";
  var isClean = params.get("clean") === "1" || navigator.webdriver === true;
  if (params.get("switcher") === "1") {
    isClean = false;
  }
  switcher.hidden = isClean;

  applyScene(requested, false);
})();
