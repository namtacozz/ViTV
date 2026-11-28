(function () {
  "use strict";

  /* =========================================================================
     Vietnamese-Only Labels & Exact Rust Enum Definitions (ZERO em-dashes)
     ========================================================================= */
  const INPUT_METHODS = [
    { id: "Telex", label: "Telex" },
    { id: "Vni", label: "VNI" },
    { id: "Viqr", label: "VIQR" },
    { id: "TelexSimple", label: "Telex đơn giản" },
    { id: "TelexSimple2", label: "Telex đơn giản 2" },
    { id: "TelexVni", label: "Telex + VNI" },
    { id: "Custom", label: "Tự định nghĩa" }
  ];

  const CHARSETS = [
    { id: "Unicode", label: "Unicode" },
    { id: "UnicodeComposite", label: "Unicode tổ hợp" },
    { id: "VniWindows", label: "VNI Windows" },
    { id: "Tcvn3", label: "TCVN3 (ABC)" },
    { id: "Viqr", label: "VIQR" }
  ];

  const SEND_STRATEGIES = [
    { id: "Default", label: "Mặc định" },
    { id: "ChromiumFix", label: "Sửa lỗi trình duyệt" },
    { id: "GameScanCode", label: "Chế độ Game (ScanCode)" },
    { id: "Clipboard", label: "Clipboard" },
    { id: "Disabled", label: "Tắt gõ tiếng Việt" }
  ];

  const SOUND_PRESETS = [
    { id: "Woodblock", label: "Gõ gỗ ấm" },
    { id: "Kalimba", label: "Đàn Kalimba" },
    { id: "TeacupBell", label: "Chuông tách trà" },
    { id: "SoftPop", label: "Bong bóng êm" },
    { id: "CreamyThock", label: "Phím cơ êm" },
    { id: "PaperFlip", label: "Lật trang giấy" }
  ];

  const TELEX_CUSTOM_PRESET = {
    acute: "s",
    grave: "f",
    hook: "r",
    tilde: "x",
    dot: "j",
    remove_tone: "z",
    a_circumflex: "a",
    e_circumflex: "e",
    o_circumflex: "o",
    d_stroke: "d",
    horn_breve: "w"
  };

  const VNI_CUSTOM_PRESET = {
    acute: "1",
    grave: "2",
    hook: "3",
    tilde: "4",
    dot: "5",
    remove_tone: "0",
    a_circumflex: "6",
    e_circumflex: "6",
    o_circumflex: "6",
    d_stroke: "9",
    horn_breve: "7"
  };

  /* =========================================================================
     State & Standalone Browser Mock Fallback
     ========================================================================= */
  const hasNativeIpc = Boolean(window.ipc && typeof window.ipc.postMessage === "function");

  function createDefaultConfig() {
    return {
      enabled_vn: true,
      charset: "Unicode",
      input_method: "Telex",
      custom_method: Object.assign({}, TELEX_CUSTOM_PRESET),
      modern_tone: true,
      free_tone: true,
      auto_capitalize: false,
      allow_fjwz: true,
      spell_check: true,
      toggle_ev_hotkey: { ctrl: true, shift: true, alt: false, win: false, key_vk: 0 },
      restore_key_hotkey: { ctrl: false, shift: false, alt: false, win: false, key_vk: 0 },
      auto_app_switch: true,
      app_modes: hasNativeIpc ? {} : { "brave.exe": true, "code.exe": false },
      game_mode: true,
      use_special_cases: false,
      special_cases: hasNativeIpc ? {} : { "brave.exe": "ChromiumFix" },
      run_as_admin: false,
      start_with_windows: false,
      show_on_startup: true,
      language: "Vi",
      theme: "System",
      sound_notify: true,
      sound_preset: "Woodblock"
    };
  }

  function detectBrowserDark() {
    try {
      return Boolean(window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches);
    } catch (_err) {
      return false;
    }
  }

  function createDefaultRuntime() {
    return {
      is_admin: false,
      system_dark: detectBrowserDark(),
      active_exe: hasNativeIpc ? "" : "brave.exe",
      version: "1.0.0",
      running_apps: hasNativeIpc ? [] : ["brave.exe", "Code.exe", "notepad.exe", "explorer.exe"]
    };
  }

  const state = {
    config: createDefaultConfig(),
    runtime: createDefaultRuntime(),
    activeTab: "typing",
    recordingTarget: null, // "ev" | "restore" | null
    newAppModeVn: true,
    showAdminBanner: false,
    toastTimer: null
  };

  function cloneConfig(cfg) {
    return JSON.parse(JSON.stringify(cfg));
  }

  function normalizeExe(raw) {
    const trimmed = String(raw || "").trim();
    if (!trimmed) return "";
    const parts = trimmed.split(/[\\/]/);
    let base = (parts[parts.length - 1] || "").trim().toLowerCase();
    if (!base) return "";
    if (!base.includes(".")) {
      base += ".exe";
    }
    return base;
  }

  function findLabel(items, id) {
    for (let i = 0; i < items.length; i++) {
      if (items[i].id === id) return items[i].label;
    }
    return id;
  }

  /* =========================================================================
     IPC Bridge (Native WebView2 + Standalone Mock)
     ========================================================================= */
  function sendCommand(cmd) {
    if (window.ipc && typeof window.ipc.postMessage === "function") {
      try {
        window.ipc.postMessage(JSON.stringify(cmd));
      } catch (_err) {
        // Ignore bridge errors gracefully
      }
      return;
    }
    handleMockCommand(cmd);
  }

  function handleMockCommand(cmd) {
    if (!cmd || !cmd.type) return;
    switch (cmd.type) {
      case "get_state":
        renderAll();
        break;
      case "update_config":
        if (cmd.config) {
          state.config = cloneConfig(cmd.config);
        }
        renderAll();
        break;
      case "toggle_ev":
        state.config.enabled_vn = !state.config.enabled_vn;
        renderAll();
        break;
      case "set_app_mode": {
        const exe = normalizeExe(cmd.exe);
        if (exe) {
          state.config.app_modes[exe] = Boolean(cmd.vn);
          renderAll();
        }
        break;
      }
      case "remove_app_mode": {
        const exe = normalizeExe(cmd.exe);
        delete state.config.app_modes[exe];
        renderAll();
        break;
      }
      case "set_special_case": {
        const exe = normalizeExe(cmd.exe);
        if (exe && cmd.strategy) {
          state.config.special_cases[exe] = cmd.strategy;
          renderAll();
        }
        break;
      }
      case "remove_special_case": {
        const exe = normalizeExe(cmd.exe);
        delete state.config.special_cases[exe];
        renderAll();
        break;
      }
      case "list_running_apps":
        state.runtime.running_apps = ["brave.exe", "Code.exe", "notepad.exe", "explorer.exe", "discord.exe"];
        renderAppsLists();
        break;
      case "test_sound": {
        const preset = cmd.preset || state.config.sound_preset || "Woodblock";
        playBrowserPreset(state.config.enabled_vn, preset);
        showToast("Đã phát âm thanh: " + findLabel(SOUND_PRESETS, preset));
        break;
      }
      case "relaunch_admin":
        state.showAdminBanner = false;
        showToast("Đang yêu cầu khởi chạy lại với quyền Admin...");
        renderSystemTab();
        break;
      case "hide_window":
        showToast("Đã ẩn cửa sổ xuống khay hệ thống");
        break;
      case "exit_app":
        showToast("Đã yêu cầu thoát ViTV");
        break;
      case "start_drag":
      case "minimize_window":
      case "set_recording_hotkey":
      default:
        break;
    }
  }

  function playBrowserPreset(isVn, preset) {
    try {
      const AudioCtx = window.AudioContext || window.webkitAudioContext;
      if (!AudioCtx) return;
      const ctx = new AudioCtx();
      const now = ctx.currentTime;
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      let dur = 0.14;

      if (preset === "Kalimba") {
        osc.type = "triangle";
        osc.frequency.setValueAtTime(isVn ? 587 : 440, now);
        osc.frequency.exponentialRampToValueAtTime(isVn ? 784 : 392, now + 0.08);
        gain.gain.setValueAtTime(0.09, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.22);
        dur = 0.23;
      } else if (preset === "TeacupBell") {
        osc.type = "sine";
        osc.frequency.setValueAtTime(isVn ? 1046 : 880, now);
        gain.gain.setValueAtTime(0.07, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.26);
        dur = 0.27;
      } else if (preset === "SoftPop") {
        osc.type = "sine";
        osc.frequency.setValueAtTime(isVn ? 360 : 480, now);
        osc.frequency.exponentialRampToValueAtTime(isVn ? 680 : 300, now + 0.07);
        gain.gain.setValueAtTime(0.1, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.09);
        dur = 0.1;
      } else if (preset === "CreamyThock") {
        osc.type = "triangle";
        osc.frequency.setValueAtTime(isVn ? 240 : 185, now);
        osc.frequency.exponentialRampToValueAtTime(110, now + 0.06);
        gain.gain.setValueAtTime(0.11, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.08);
        dur = 0.09;
      } else if (preset === "PaperFlip") {
        osc.type = "sine";
        osc.frequency.setValueAtTime(isVn ? 520 : 410, now);
        osc.frequency.linearRampToValueAtTime(isVn ? 620 : 350, now + 0.05);
        gain.gain.setValueAtTime(0.06, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.08);
        dur = 0.09;
      } else {
        osc.type = "sine";
        osc.frequency.setValueAtTime(isVn ? 740 : 540, now);
        osc.frequency.exponentialRampToValueAtTime(isVn ? 690 : 490, now + 0.07);
        gain.gain.setValueAtTime(0.1, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.1);
        dur = 0.11;
      }

      osc.connect(gain);
      gain.connect(ctx.destination);
      osc.start(now);
      osc.stop(now + dur);
    } catch (_err) {
      // AudioContext may be blocked without user gesture
    }
  }

  window.__VITV_RECEIVE__ = function (msg) {
    try {
      const payload = typeof msg === "string" ? JSON.parse(msg) : msg;
      if (!payload || typeof payload !== "object") return;
      if (payload.type === "state") {
        if (payload.config) {
          state.config = Object.assign(createDefaultConfig(), payload.config);
          state.config.language = "Vi";
          state.config.custom_method = Object.assign(
            {},
            TELEX_CUSTOM_PRESET,
            payload.config.custom_method || {}
          );
          state.config.app_modes = Object.assign({}, payload.config.app_modes || {});
          state.config.special_cases = Object.assign({}, payload.config.special_cases || {});
          if (!state.config.sound_preset) {
            state.config.sound_preset = "Woodblock";
          }
        }
        if (payload.runtime) {
          state.runtime = Object.assign(createDefaultRuntime(), payload.runtime);
        }
        if (state.runtime.is_admin) {
          state.showAdminBanner = false;
        }
        renderAll();
      }
    } catch (_err) {
      // Ignore malformed IPC payloads
    }
  };

  function commitConfig(mutator) {
    const next = cloneConfig(state.config);
    next.language = "Vi";
    mutator(next);
    state.config = next;
    renderAll();
    sendCommand({ type: "update_config", config: next });
  }

  /* =========================================================================
     Windows VK Code Mapping for Hotkey Capture
     ========================================================================= */
  const VK_NAMES = {
    0x08: "Backspace",
    0x09: "Tab",
    0x0D: "Enter",
    0x13: "Pause",
    0x14: "CapsLock",
    0x1B: "Esc",
    0x20: "Space",
    0x21: "PgUp",
    0x22: "PgDn",
    0x23: "End",
    0x24: "Home",
    0x25: "Left",
    0x26: "Up",
    0x27: "Right",
    0x28: "Down",
    0x2D: "Insert",
    0x2E: "Delete",
    0x6A: "Num*",
    0x6B: "Num+",
    0x6D: "Num-",
    0x6E: "Num.",
    0x6F: "Num/",
    0xBA: ";",
    0xBB: "=",
    0xBC: ",",
    0xBD: "-",
    0xBE: ".",
    0xBF: "/",
    0xC0: "`",
    0xDB: "[",
    0xDC: "\\",
    0xDD: "]",
    0xDE: "'"
  };

  const CODE_TO_VK = {
    Space: 0x20,
    Escape: 0x1B,
    Tab: 0x09,
    Enter: 0x0D,
    Backspace: 0x08,
    Delete: 0x2E,
    Insert: 0x2D,
    Home: 0x24,
    End: 0x23,
    PageUp: 0x21,
    PageDown: 0x22,
    ArrowLeft: 0x25,
    ArrowUp: 0x26,
    ArrowRight: 0x27,
    ArrowDown: 0x28,
    Semicolon: 0xBA,
    Equal: 0xBB,
    Comma: 0xBC,
    Minus: 0xBD,
    Period: 0xBE,
    Slash: 0xBF,
    Backquote: 0xC0,
    BracketLeft: 0xDB,
    Backslash: 0xDC,
    BracketRight: 0xDD,
    Quote: 0xDE
  };

  function vkToLabel(vk) {
    if (!vk || vk === 0) return "Không";
    if (vk >= 0x41 && vk <= 0x5A) return String.fromCharCode(vk);
    if (vk >= 0x30 && vk <= 0x39) return String.fromCharCode(vk);
    if (vk >= 0x70 && vk <= 0x7B) return "F" + (vk - 0x6F);
    if (vk >= 0x60 && vk <= 0x69) return "Num" + (vk - 0x60);
    return VK_NAMES[vk] || ("0x" + vk.toString(16).toUpperCase());
  }

  function eventToVk(e) {
    const code = e.code || "";
    if (/^Key[A-Z]$/.test(code)) {
      return code.charCodeAt(3);
    }
    if (/^Digit[0-9]$/.test(code)) {
      return code.charCodeAt(5);
    }
    if (/^F([1-9]|1[0-2])$/.test(code)) {
      return 0x6F + parseInt(code.slice(1), 10);
    }
    if (/^Numpad[0-9]$/.test(code)) {
      return 0x60 + parseInt(code.slice(6), 10);
    }
    if (CODE_TO_VK[code]) {
      return CODE_TO_VK[code];
    }
    if (typeof e.keyCode === "number" && e.keyCode > 0) {
      return e.keyCode;
    }
    return 0;
  }

  function isModifierKey(e) {
    return (
      e.key === "Control" ||
      e.key === "Shift" ||
      e.key === "Alt" ||
      e.key === "Meta" ||
      e.key === "OS" ||
      e.keyCode === 16 ||
      e.keyCode === 17 ||
      e.keyCode === 18 ||
      e.keyCode === 91 ||
      e.keyCode === 92
    );
  }

  function formatHotkeyCombo(hk) {
    if (!hk) return "Đã tắt";
    const parts = [];
    if (hk.ctrl) parts.push("Ctrl");
    if (hk.shift) parts.push("Shift");
    if (hk.alt) parts.push("Alt");
    if (hk.win) parts.push("Win");
    if (hk.key_vk && hk.key_vk !== 0) {
      parts.push(vkToLabel(hk.key_vk));
    }
    if (parts.length === 0) {
      return "Đã tắt";
    }
    return parts.join(" + ");
  }

  /* =========================================================================
     DOM References
     ========================================================================= */
  const el = {
    cozyHeader: document.getElementById("cozyHeader"),
    versionPill: document.getElementById("versionPill"),
    adminHeaderPill: document.getElementById("adminHeaderPill"),
    modeBtnV: document.getElementById("modeBtnV"),
    modeBtnE: document.getElementById("modeBtnE"),
    inputMethodSelect: document.getElementById("inputMethodSelect"),
    openCustomMethodBtn: document.getElementById("openCustomMethodBtn"),
    charsetSelect: document.getElementById("charsetSelect"),
    closeWinBtn: document.getElementById("closeWinBtn"),
    exitAppBtn: document.getElementById("exitAppBtn"),

    folderTabs: Array.from(document.querySelectorAll(".folder-tab")),
    tabPanels: Array.from(document.querySelectorAll(".tab-panel")),
    contentPane: document.getElementById("contentPane"),

    toggleModernTone: document.getElementById("toggleModernTone"),
    toggleFreeTone: document.getElementById("toggleFreeTone"),
    toggleAutoCap: document.getElementById("toggleAutoCap"),
    toggleAllowFjwz: document.getElementById("toggleAllowFjwz"),
    toggleSpellCheck: document.getElementById("toggleSpellCheck"),

    cardHotkeyEv: document.getElementById("cardHotkeyEv"),
    cardHotkeyRestore: document.getElementById("cardHotkeyRestore"),
    previewHotkeyEv: document.getElementById("previewHotkeyEv"),
    previewHotkeyRestore: document.getElementById("previewHotkeyRestore"),
    captureKeyEv: document.getElementById("captureKeyEv"),
    captureKeyRestore: document.getElementById("captureKeyRestore"),
    clearKeyEv: document.getElementById("clearKeyEv"),
    clearKeyRestore: document.getElementById("clearKeyRestore"),
    modCheckboxes: Array.from(document.querySelectorAll("input[data-hk][data-mod]")),

    activeExeChip: document.getElementById("activeExeChip"),
    toggleAutoAppSwitch: document.getElementById("toggleAutoAppSwitch"),
    appModeInput: document.getElementById("appModeInput"),
    runningAppsDatalist: document.getElementById("runningAppsDatalist"),
    runningAppsChips: document.getElementById("runningAppsChips"),
    refreshRunningAppsBtn1: document.getElementById("refreshRunningAppsBtn1"),
    refreshRunningAppsBtn2: document.getElementById("refreshRunningAppsBtn2"),
    newAppModeSeg: document.getElementById("newAppModeSeg"),
    addAppModeBtn: document.getElementById("addAppModeBtn"),
    appModesList: document.getElementById("appModesList"),
    toggleGameMode: document.getElementById("toggleGameMode"),
    toggleSpecialCases: document.getElementById("toggleSpecialCases"),
    specialCaseInput: document.getElementById("specialCaseInput"),
    specialStrategySelect: document.getElementById("specialStrategySelect"),
    addSpecialCaseBtn: document.getElementById("addSpecialCaseBtn"),
    specialCasesList: document.getElementById("specialCasesList"),

    adminInlineBadge: document.getElementById("adminInlineBadge"),
    toggleRunAsAdmin: document.getElementById("toggleRunAsAdmin"),
    adminRelaunchBanner: document.getElementById("adminRelaunchBanner"),
    cancelRelaunchAdminBtn: document.getElementById("cancelRelaunchAdminBtn"),
    confirmRelaunchAdminBtn: document.getElementById("confirmRelaunchAdminBtn"),
    toggleStartWithWindows: document.getElementById("toggleStartWithWindows"),
    toggleShowOnStartup: document.getElementById("toggleShowOnStartup"),
    themeSegmented: document.getElementById("themeSegmented"),
    toggleSoundNotify: document.getElementById("toggleSoundNotify"),
    soundPresetRow: document.getElementById("soundPresetRow"),
    soundPresetSelect: document.getElementById("soundPresetSelect"),
    testSoundBtn: document.getElementById("testSoundBtn"),

    customMethodModal: document.getElementById("customMethodModal"),
    closeCustomModalBtn: document.getElementById("closeCustomModalBtn"),
    cancelCustomModalBtn: document.getElementById("cancelCustomModalBtn"),
    saveCustomModalBtn: document.getElementById("saveCustomModalBtn"),
    resetCustomTelexBtn: document.getElementById("resetCustomTelexBtn"),
    resetCustomVniBtn: document.getElementById("resetCustomVniBtn"),
    customKeyInputs: Array.from(document.querySelectorAll(".custom-key-input")),

    cozyToast: document.getElementById("cozyToast")
  };

  /* =========================================================================
     Rendering Functions
     ========================================================================= */
  function showToast(message) {
    if (!el.cozyToast) return;
    el.cozyToast.textContent = message;
    el.cozyToast.hidden = false;
    if (state.toastTimer) {
      clearTimeout(state.toastTimer);
    }
    state.toastTimer = setTimeout(function () {
      el.cozyToast.hidden = true;
    }, 2000);
  }

  function resolveEffectiveTheme() {
    const mode = state.config.theme;
    if (mode === "Dark") return "dark";
    if (mode === "Light") return "light";
    return state.runtime.system_dark ? "dark" : "light";
  }

  function renderTheme() {
    document.documentElement.setAttribute("data-theme", resolveEffectiveTheme());
  }

  function populateSelectOptions(selectEl, items, currentValue) {
    selectEl.innerHTML = "";
    for (let i = 0; i < items.length; i++) {
      const item = items[i];
      const opt = document.createElement("option");
      opt.value = item.id;
      opt.textContent = item.label;
      if (item.id === currentValue) {
        opt.selected = true;
      }
      selectEl.appendChild(opt);
    }
  }

  function renderHeader() {
    const cfg = state.config;
    el.versionPill.textContent = "v" + (state.runtime.version || "1.0.0");
    el.adminHeaderPill.hidden = !state.runtime.is_admin;

    el.modeBtnV.classList.toggle("is-active", cfg.enabled_vn);
    el.modeBtnV.setAttribute("aria-pressed", String(cfg.enabled_vn));
    el.modeBtnE.classList.toggle("is-active", !cfg.enabled_vn);
    el.modeBtnE.setAttribute("aria-pressed", String(!cfg.enabled_vn));

    populateSelectOptions(el.inputMethodSelect, INPUT_METHODS, cfg.input_method);
    populateSelectOptions(el.charsetSelect, CHARSETS, cfg.charset);
  }

  function renderTypingTab() {
    const cfg = state.config;
    el.toggleModernTone.checked = Boolean(cfg.modern_tone);
    el.toggleFreeTone.checked = Boolean(cfg.free_tone);
    el.toggleAutoCap.checked = Boolean(cfg.auto_capitalize);
    el.toggleAllowFjwz.checked = Boolean(cfg.allow_fjwz);
    el.toggleSpellCheck.checked = Boolean(cfg.spell_check);
  }

  function renderHotkeysTab() {
    const hkEv = state.config.toggle_ev_hotkey || { ctrl: false, shift: false, alt: false, win: false, key_vk: 0 };
    const hkRes = state.config.restore_key_hotkey || { ctrl: false, shift: false, alt: false, win: false, key_vk: 0 };

    el.previewHotkeyEv.textContent = formatHotkeyCombo(hkEv);
    el.previewHotkeyRestore.textContent = formatHotkeyCombo(hkRes);

    for (let i = 0; i < el.modCheckboxes.length; i++) {
      const cb = el.modCheckboxes[i];
      const target = cb.getAttribute("data-hk") === "ev" ? hkEv : hkRes;
      const mod = cb.getAttribute("data-mod");
      cb.checked = Boolean(target[mod]);
    }

    const recEv = state.recordingTarget === "ev";
    const recRes = state.recordingTarget === "restore";

    el.cardHotkeyEv.classList.toggle("is-recording", recEv);
    el.captureKeyEv.classList.toggle("is-recording", recEv);
    el.captureKeyEv.textContent = recEv ? "Nhấn phím..." : vkToLabel(hkEv.key_vk);
    el.clearKeyEv.hidden = !hkEv.key_vk || recEv;

    el.cardHotkeyRestore.classList.toggle("is-recording", recRes);
    el.captureKeyRestore.classList.toggle("is-recording", recRes);
    el.captureKeyRestore.textContent = recRes ? "Nhấn phím..." : vkToLabel(hkRes.key_vk);
    el.clearKeyRestore.hidden = !hkRes.key_vk || recRes;
  }

  function renderAppsLists() {
    const cfg = state.config;
    el.toggleAutoAppSwitch.checked = Boolean(cfg.auto_app_switch);
    el.toggleGameMode.checked = Boolean(cfg.game_mode);
    el.toggleSpecialCases.checked = Boolean(cfg.use_special_cases);

    if (state.runtime.active_exe) {
      el.activeExeChip.textContent = "Đang mở: " + state.runtime.active_exe;
      el.activeExeChip.className = "inline-badge mono is-admin";
      el.activeExeChip.hidden = false;
    } else {
      el.activeExeChip.hidden = true;
    }

    const segBtns = el.newAppModeSeg.querySelectorAll(".mini-seg-btn");
    for (let i = 0; i < segBtns.length; i++) {
      const btnVn = segBtns[i].getAttribute("data-vn") === "true";
      segBtns[i].classList.toggle("is-active", btnVn === state.newAppModeVn);
    }

    const running = Array.isArray(state.runtime.running_apps) ? state.runtime.running_apps : [];
    el.runningAppsDatalist.innerHTML = "";
    el.runningAppsChips.innerHTML = "";
    for (let i = 0; i < running.length; i++) {
      const exeName = running[i];
      const opt = document.createElement("option");
      opt.value = exeName;
      el.runningAppsDatalist.appendChild(opt);

      if (i < 6) {
        const chip = document.createElement("button");
        chip.type = "button";
        chip.className = "running-chip";
        chip.textContent = "+ " + exeName;
        chip.addEventListener("click", function () {
          el.appModeInput.value = exeName;
          el.appModeInput.focus();
        });
        el.runningAppsChips.appendChild(chip);
      }
    }

    const prevStrat = el.specialStrategySelect.value || "ChromiumFix";
    populateSelectOptions(el.specialStrategySelect, SEND_STRATEGIES, prevStrat);

    const modeKeys = Object.keys(cfg.app_modes || {}).sort();
    el.appModesList.innerHTML = "";
    if (modeKeys.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-state";
      empty.textContent = "Chưa có ứng dụng nào được lưu. Thêm ứng dụng phía trên hoặc chuyển V/E khi đang mở app.";
      el.appModesList.appendChild(empty);
    } else {
      for (let i = 0; i < modeKeys.length; i++) {
        const exe = modeKeys[i];
        const isVn = Boolean(cfg.app_modes[exe]);

        const row = document.createElement("div");
        row.className = "rule-item";

        const nameEl = document.createElement("span");
        nameEl.className = "rule-exe mono";
        nameEl.textContent = exe;

        const actions = document.createElement("div");
        actions.className = "rule-actions";

        const toggleBtn = document.createElement("button");
        toggleBtn.type = "button";
        toggleBtn.className = "ve-pill-toggle " + (isVn ? "is-vn" : "is-en");
        toggleBtn.textContent = isVn ? "V (Việt)" : "E (Anh)";
        toggleBtn.addEventListener("click", function () {
          const nextVn = !isVn;
          state.config.app_modes[exe] = nextVn;
          renderAppsLists();
          sendCommand({ type: "set_app_mode", exe: exe, vn: nextVn });
        });

        const delBtn = document.createElement("button");
        delBtn.type = "button";
        delBtn.className = "delete-btn";
        delBtn.title = "Xoá mục này";
        delBtn.setAttribute("aria-label", "Xoá mục này");
        delBtn.textContent = "×";
        delBtn.addEventListener("click", function () {
          delete state.config.app_modes[exe];
          renderAppsLists();
          sendCommand({ type: "remove_app_mode", exe: exe });
        });

        actions.appendChild(toggleBtn);
        actions.appendChild(delBtn);
        row.appendChild(nameEl);
        row.appendChild(actions);
        el.appModesList.appendChild(row);
      }
    }

    const specialKeys = Object.keys(cfg.special_cases || {}).sort();
    el.specialCasesList.innerHTML = "";
    if (specialKeys.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-state";
      empty.textContent = "Chưa có quy tắc ứng dụng đặc biệt nào.";
      el.specialCasesList.appendChild(empty);
    } else {
      for (let i = 0; i < specialKeys.length; i++) {
        const exe = specialKeys[i];
        const strat = cfg.special_cases[exe];

        const row = document.createElement("div");
        row.className = "rule-item";

        const nameEl = document.createElement("span");
        nameEl.className = "rule-exe mono";
        nameEl.textContent = exe;

        const actions = document.createElement("div");
        actions.className = "rule-actions";

        const wrap = document.createElement("div");
        wrap.className = "select-wrap";
        const sel = document.createElement("select");
        sel.className = "cozy-select";
        populateSelectOptions(sel, SEND_STRATEGIES, strat);
        sel.addEventListener("change", function () {
          const nextStrategy = sel.value;
          state.config.special_cases[exe] = nextStrategy;
          sendCommand({ type: "set_special_case", exe: exe, strategy: nextStrategy });
        });
        wrap.appendChild(sel);

        const delBtn = document.createElement("button");
        delBtn.type = "button";
        delBtn.className = "delete-btn";
        delBtn.title = "Xoá mục này";
        delBtn.setAttribute("aria-label", "Xoá mục này");
        delBtn.textContent = "×";
        delBtn.addEventListener("click", function () {
          delete state.config.special_cases[exe];
          renderAppsLists();
          sendCommand({ type: "remove_special_case", exe: exe });
        });

        actions.appendChild(wrap);
        actions.appendChild(delBtn);
        row.appendChild(nameEl);
        row.appendChild(actions);
        el.specialCasesList.appendChild(row);
      }
    }
  }

  function renderSystemTab() {
    const cfg = state.config;
    const isAdmin = Boolean(state.runtime.is_admin);

    el.toggleRunAsAdmin.checked = Boolean(cfg.run_as_admin);
    el.toggleStartWithWindows.checked = Boolean(cfg.start_with_windows);
    el.toggleShowOnStartup.checked = Boolean(cfg.show_on_startup);
    el.toggleSoundNotify.checked = Boolean(cfg.sound_notify);

    el.soundPresetRow.classList.toggle("is-dimmed", !cfg.sound_notify);
    populateSelectOptions(el.soundPresetSelect, SOUND_PRESETS, cfg.sound_preset || "Woodblock");

    const badgeText = isAdmin ? "Đang chạy Admin" : "Quyền người dùng";
    el.adminInlineBadge.textContent = badgeText;
    el.adminInlineBadge.classList.toggle("is-admin", isAdmin);
    el.adminInlineBadge.classList.toggle("is-standard", !isAdmin);

    el.adminRelaunchBanner.hidden = !(state.showAdminBanner && !isAdmin);

    const themeBtns = el.themeSegmented.querySelectorAll(".seg-btn");
    for (let i = 0; i < themeBtns.length; i++) {
      themeBtns[i].classList.toggle("is-active", themeBtns[i].getAttribute("data-theme-mode") === cfg.theme);
    }
  }

  function renderAll() {
    renderTheme();
    renderHeader();
    renderTypingTab();
    renderHotkeysTab();
    renderAppsLists();
    renderSystemTab();
  }

  /* =========================================================================
     Tab Navigation & Hotkey Recording Helpers
     ========================================================================= */
  function setActiveTab(tabName) {
    stopHotkeyRecording();
    state.activeTab = tabName;

    for (let i = 0; i < el.folderTabs.length; i++) {
      const tab = el.folderTabs[i];
      const active = tab.getAttribute("data-tab") === tabName;
      tab.classList.toggle("is-active", active);
      tab.setAttribute("aria-selected", String(active));
    }

    for (let i = 0; i < el.tabPanels.length; i++) {
      const panel = el.tabPanels[i];
      const active = panel.id === "panel-" + tabName;
      panel.hidden = !active;
      panel.classList.toggle("is-active", active);
    }

    if (el.contentPane) {
      el.contentPane.scrollTop = 0;
    }

    if (tabName === "apps") {
      sendCommand({ type: "list_running_apps" });
    }
  }

  function startHotkeyRecording(target) {
    if (state.recordingTarget === target) {
      stopHotkeyRecording();
      return;
    }
    state.recordingTarget = target;
    sendCommand({ type: "set_recording_hotkey", active: true });
    renderHotkeysTab();
  }

  function stopHotkeyRecording() {
    if (!state.recordingTarget) return;
    state.recordingTarget = null;
    sendCommand({ type: "set_recording_hotkey", active: false });
    renderHotkeysTab();
  }

  /* =========================================================================
     Custom Input Method Modal
     ========================================================================= */
  function openCustomMethodModal() {
    stopHotkeyRecording();
    const map = state.config.custom_method || TELEX_CUSTOM_PRESET;
    for (let i = 0; i < el.customKeyInputs.length; i++) {
      const inp = el.customKeyInputs[i];
      const field = inp.getAttribute("data-cm");
      inp.value = map[field] || "";
    }
    el.customMethodModal.hidden = false;
  }

  function closeCustomMethodModal() {
    el.customMethodModal.hidden = true;
  }

  function fillCustomModalPreset(preset) {
    for (let i = 0; i < el.customKeyInputs.length; i++) {
      const inp = el.customKeyInputs[i];
      const field = inp.getAttribute("data-cm");
      inp.value = preset[field] || "";
    }
  }

  function saveCustomMethodModal() {
    const nextMap = {};
    for (let i = 0; i < el.customKeyInputs.length; i++) {
      const inp = el.customKeyInputs[i];
      const field = inp.getAttribute("data-cm");
      nextMap[field] = inp.value.trim().toLowerCase().slice(0, 1);
    }
    commitConfig(function (cfg) {
      cfg.custom_method = Object.assign({}, TELEX_CUSTOM_PRESET, nextMap);
      cfg.input_method = "Custom";
    });
    closeCustomMethodModal();
    showToast("Đã lưu kiểu gõ tự định nghĩa");
  }

  /* =========================================================================
     Event Wiring
     ========================================================================= */
  // Draggable Cozy Header (empty areas initiate native drag)
  el.cozyHeader.addEventListener("mousedown", function (e) {
    if (e.button !== 0) return;
    if (e.target.closest("button, select, input, option, .mode-switcher, .select-wrap")) return;
    sendCommand({ type: "start_drag" });
  });

  el.closeWinBtn.addEventListener("click", function () {
    sendCommand({ type: "hide_window" });
  });

  el.exitAppBtn.addEventListener("click", function () {
    sendCommand({ type: "exit_app" });
  });

  // Notebook Folder Tabs
  for (let i = 0; i < el.folderTabs.length; i++) {
    el.folderTabs[i].addEventListener("click", function (e) {
      const tab = e.currentTarget.getAttribute("data-tab");
      if (tab) setActiveTab(tab);
    });
  }

  // Header V / E Mode Switcher
  el.modeBtnV.addEventListener("click", function () {
    if (!state.config.enabled_vn) {
      commitConfig(function (cfg) {
        cfg.enabled_vn = true;
      });
    }
  });

  el.modeBtnE.addEventListener("click", function () {
    if (state.config.enabled_vn) {
      commitConfig(function (cfg) {
        cfg.enabled_vn = false;
      });
    }
  });

  el.inputMethodSelect.addEventListener("change", function () {
    const method = el.inputMethodSelect.value;
    commitConfig(function (cfg) {
      cfg.input_method = method;
    });
  });

  el.openCustomMethodBtn.addEventListener("click", openCustomMethodModal);

  el.charsetSelect.addEventListener("change", function () {
    const cs = el.charsetSelect.value;
    commitConfig(function (cfg) {
      cfg.charset = cs;
    });
  });

  // Tab 1: Gõ phím
  el.toggleModernTone.addEventListener("change", function () {
    commitConfig(function (cfg) {
      cfg.modern_tone = el.toggleModernTone.checked;
    });
  });

  el.toggleFreeTone.addEventListener("change", function () {
    commitConfig(function (cfg) {
      cfg.free_tone = el.toggleFreeTone.checked;
    });
  });

  el.toggleAutoCap.addEventListener("change", function () {
    commitConfig(function (cfg) {
      cfg.auto_capitalize = el.toggleAutoCap.checked;
    });
  });

  el.toggleAllowFjwz.addEventListener("change", function () {
    commitConfig(function (cfg) {
      cfg.allow_fjwz = el.toggleAllowFjwz.checked;
    });
  });

  el.toggleSpellCheck.addEventListener("change", function () {
    commitConfig(function (cfg) {
      cfg.spell_check = el.toggleSpellCheck.checked;
    });
  });

  // Tab 2: Phím tắt
  for (let i = 0; i < el.modCheckboxes.length; i++) {
    el.modCheckboxes[i].addEventListener("change", function (e) {
      const cb = e.currentTarget;
      const isEv = cb.getAttribute("data-hk") === "ev";
      const mod = cb.getAttribute("data-mod");
      commitConfig(function (cfg) {
        const hk = isEv ? cfg.toggle_ev_hotkey : cfg.restore_key_hotkey;
        hk[mod] = cb.checked;
      });
    });
  }

  el.captureKeyEv.addEventListener("click", function (e) {
    e.stopPropagation();
    startHotkeyRecording("ev");
  });

  el.captureKeyRestore.addEventListener("click", function (e) {
    e.stopPropagation();
    startHotkeyRecording("restore");
  });

  el.clearKeyEv.addEventListener("click", function () {
    stopHotkeyRecording();
    commitConfig(function (cfg) {
      cfg.toggle_ev_hotkey.key_vk = 0;
    });
  });

  el.clearKeyRestore.addEventListener("click", function () {
    stopHotkeyRecording();
    commitConfig(function (cfg) {
      cfg.restore_key_hotkey.key_vk = 0;
    });
  });

  // Global keydown for Hotkey Capture & Modal Escape
  window.addEventListener("keydown", function (e) {
    if (!el.customMethodModal.hidden) {
      if (e.key === "Escape") {
        e.preventDefault();
        closeCustomMethodModal();
      }
      return;
    }

    if (!state.recordingTarget) return;

    e.preventDefault();
    e.stopPropagation();

    if (isModifierKey(e)) {
      return;
    }

    const target = state.recordingTarget;
    let capturedVk = 0;
    if (e.key === "Escape" || e.key === "Backspace" || e.key === "Delete") {
      capturedVk = 0;
    } else {
      capturedVk = eventToVk(e);
    }

    state.recordingTarget = null;
    sendCommand({ type: "set_recording_hotkey", active: false });

    commitConfig(function (cfg) {
      const hk = target === "ev" ? cfg.toggle_ev_hotkey : cfg.restore_key_hotkey;
      hk.key_vk = capturedVk;
    });
  });

  window.addEventListener("click", function (e) {
    if (!state.recordingTarget) return;
    if (e.target !== el.captureKeyEv && e.target !== el.captureKeyRestore) {
      stopHotkeyRecording();
    }
  });

  // Tab 3: Ứng dụng
  el.toggleAutoAppSwitch.addEventListener("change", function () {
    commitConfig(function (cfg) {
      cfg.auto_app_switch = el.toggleAutoAppSwitch.checked;
    });
  });

  el.toggleGameMode.addEventListener("change", function () {
    commitConfig(function (cfg) {
      cfg.game_mode = el.toggleGameMode.checked;
    });
  });

  el.toggleSpecialCases.addEventListener("change", function () {
    commitConfig(function (cfg) {
      cfg.use_special_cases = el.toggleSpecialCases.checked;
    });
  });

  el.newAppModeSeg.addEventListener("click", function (e) {
    const btn = e.target.closest(".mini-seg-btn");
    if (!btn) return;
    state.newAppModeVn = btn.getAttribute("data-vn") === "true";
    renderAppsLists();
  });

  function addAppModeFromInput() {
    const exe = normalizeExe(el.appModeInput.value);
    if (!exe) {
      showToast("Vui lòng nhập tên tệp .exe hợp lệ");
      el.appModeInput.focus();
      return;
    }
    const vn = state.newAppModeVn;
    state.config.app_modes[exe] = vn;
    el.appModeInput.value = "";
    renderAppsLists();
    sendCommand({ type: "set_app_mode", exe: exe, vn: vn });
  }

  el.addAppModeBtn.addEventListener("click", addAppModeFromInput);
  el.appModeInput.addEventListener("keydown", function (e) {
    if (e.key === "Enter") {
      e.preventDefault();
      addAppModeFromInput();
    }
  });

  function addSpecialCaseFromInput() {
    const exe = normalizeExe(el.specialCaseInput.value);
    if (!exe) {
      showToast("Vui lòng nhập tên tệp .exe hợp lệ");
      el.specialCaseInput.focus();
      return;
    }
    const strategy = el.specialStrategySelect.value || "Default";
    state.config.special_cases[exe] = strategy;
    el.specialCaseInput.value = "";
    renderAppsLists();
    sendCommand({ type: "set_special_case", exe: exe, strategy: strategy });
  }

  el.addSpecialCaseBtn.addEventListener("click", addSpecialCaseFromInput);
  el.specialCaseInput.addEventListener("keydown", function (e) {
    if (e.key === "Enter") {
      e.preventDefault();
      addSpecialCaseFromInput();
    }
  });

  function refreshRunningApps() {
    sendCommand({ type: "list_running_apps" });
    showToast("Đã cập nhật danh sách ứng dụng đang mở");
  }

  el.refreshRunningAppsBtn1.addEventListener("click", refreshRunningApps);
  el.refreshRunningAppsBtn2.addEventListener("click", refreshRunningApps);

  // Tab 4: Hệ thống
  el.toggleRunAsAdmin.addEventListener("change", function () {
    const wantAdmin = el.toggleRunAsAdmin.checked;
    state.showAdminBanner = wantAdmin && !state.runtime.is_admin;
    commitConfig(function (cfg) {
      cfg.run_as_admin = wantAdmin;
    });
  });

  el.cancelRelaunchAdminBtn.addEventListener("click", function () {
    state.showAdminBanner = false;
    renderSystemTab();
  });

  el.confirmRelaunchAdminBtn.addEventListener("click", function () {
    sendCommand({ type: "relaunch_admin" });
  });

  el.toggleStartWithWindows.addEventListener("change", function () {
    commitConfig(function (cfg) {
      cfg.start_with_windows = el.toggleStartWithWindows.checked;
    });
  });

  el.toggleShowOnStartup.addEventListener("change", function () {
    commitConfig(function (cfg) {
      cfg.show_on_startup = el.toggleShowOnStartup.checked;
    });
  });

  el.themeSegmented.addEventListener("click", function (e) {
    const btn = e.target.closest(".seg-btn");
    if (!btn) return;
    const mode = btn.getAttribute("data-theme-mode");
    if (mode && mode !== state.config.theme) {
      commitConfig(function (cfg) {
        cfg.theme = mode;
      });
    }
  });

  el.toggleSoundNotify.addEventListener("change", function () {
    commitConfig(function (cfg) {
      cfg.sound_notify = el.toggleSoundNotify.checked;
    });
  });

  el.soundPresetSelect.addEventListener("change", function () {
    const preset = el.soundPresetSelect.value || "Woodblock";
    commitConfig(function (cfg) {
      cfg.sound_preset = preset;
    });
    sendCommand({ type: "test_sound", preset: preset });
  });

  el.testSoundBtn.addEventListener("click", function () {
    sendCommand({ type: "test_sound", preset: state.config.sound_preset || "Woodblock" });
  });

  // Modal controls
  el.closeCustomModalBtn.addEventListener("click", closeCustomMethodModal);
  el.cancelCustomModalBtn.addEventListener("click", closeCustomMethodModal);
  el.saveCustomModalBtn.addEventListener("click", saveCustomMethodModal);
  el.resetCustomTelexBtn.addEventListener("click", function () {
    fillCustomModalPreset(TELEX_CUSTOM_PRESET);
  });
  el.resetCustomVniBtn.addEventListener("click", function () {
    fillCustomModalPreset(VNI_CUSTOM_PRESET);
  });
  el.customMethodModal.addEventListener("click", function (e) {
    if (e.target === el.customMethodModal) {
      closeCustomMethodModal();
    }
  });

  // Follow OS dark-mode changes in standalone browser mode
  if (!hasNativeIpc && window.matchMedia) {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onSchemeChange = function (evt) {
      state.runtime.system_dark = Boolean(evt.matches);
      renderTheme();
    };
    if (typeof mq.addEventListener === "function") {
      mq.addEventListener("change", onSchemeChange);
    }
  }

  /* =========================================================================
     Initial Boot
     ========================================================================= */
  renderAll();
  if (hasNativeIpc) {
    sendCommand({ type: "get_state" });
  }
})();
