const INSTALL_OPTIONS = {
  windows: {
    command:
      'irm https://raw.githubusercontent.com/ZICKOr/megacode/main/scripts/install.ps1 | iex',
    note: 'Installs megacode CLI, updates PATH, and adds the MegaCode Desktop app shortcut. Launch GUI anytime with megacode --gui.',
  },
  unix: {
    command:
      'curl -fsSL https://raw.githubusercontent.com/ZICKOr/megacode/main/scripts/install.sh | bash',
    note: 'Works on macOS, Linux, and Termux with SHA-256 verification and automatic shell PATH setup.',
  },
  source: {
    command:
      'git clone https://github.com/ZICKOr/megacode.git && cd megacode && cargo build --release --bin megacode',
    note: 'Builds CLI and embedded desktop workbench from Rust source (requires Rust 1.94+ and Node.js 22 for GUI assets).',
  },
};

const WORKFLOW_PREVIEWS = {
  routing: `$ megacode free scan
Probing 28 configured endpoints and custom OpenAI-compatible hosts...
  groq        llama-3.3-70b-versatile          184 ms   verified
  cerebras    qwen-3-coder-480b                212 ms   verified
  nvidia-nim  mistralai/mistral-large-4-1t     340 ms   verified
  github-models  gpt-4o                        390 ms   verified
Active chain locked: groq -> cerebras -> nvidia-nim -> openrouter (:free)`,
  tokens: `$ megacode tokens
NoBleed Token Saver: active (style: lite -> full @ 20k -> ultra @ 60k)
  RTK command filter     saved 18,420 tok
  >16 KB disk spill      saved 14,900 tok
  Outline & dedup read   saved 11,310 tok
Total context preserved  44,630 tok (68% lean)`,
  github: `$ megacode github login
Open https://github.com/login/device and confirm code.
Logged in to GitHub as @ZICKOr (repo, read:user, workflow)
Agent git auto-auth: active via ephemeral GIT_CONFIG headers
Free router github-models: ready`,
  desktop: `$ megacode --gui
Opening MegaCode Desktop (WebView2 / WKWebView)...
  Workspace:  D:\\my-project
  Tabs ready: Chat | Files | Diffs | Terminal
  Shortcuts:  Start Menu & Desktop linked via MegaCode.Desktop.exe`,
};

const header = document.getElementById('top-nav');
const commandEl = document.getElementById('install-command');
const noteEl = document.getElementById('install-note');
const copyBtn = document.getElementById('copy-command-btn');
const feedbackEl = document.getElementById('copy-feedback');
const workflowPreviewEl = document.getElementById('workflow-preview');

function updateHeaderScrollState() {
  if (!header) return;
  header.classList.toggle('is-scrolled', window.scrollY > 12);
}

window.addEventListener('scroll', updateHeaderScrollState, { passive: true });
updateHeaderScrollState();

document.querySelectorAll('[data-platform]').forEach((btn) => {
  btn.addEventListener('click', () => {
    const key = btn.getAttribute('data-platform');
    const entry = key && INSTALL_OPTIONS[key];
    if (!entry || !commandEl || !noteEl) return;

    document.querySelectorAll('[data-platform]').forEach((other) => {
      const active = other === btn;
      other.classList.toggle('is-active', active);
      other.setAttribute('aria-selected', String(active));
    });

    commandEl.textContent = entry.command;
    noteEl.textContent = entry.note;
    if (feedbackEl) feedbackEl.textContent = '';
  });
});

document.querySelectorAll('[data-workflow]').forEach((btn) => {
  btn.addEventListener('click', () => {
    const key = btn.getAttribute('data-workflow');
    const text = key && WORKFLOW_PREVIEWS[key];
    if (!text || !workflowPreviewEl) return;

    document.querySelectorAll('[data-workflow]').forEach((other) => {
      const active = other === btn;
      other.classList.toggle('is-active', active);
      other.setAttribute('aria-selected', String(active));
    });

    const codeEl = workflowPreviewEl.querySelector('code');
    if (codeEl) {
      codeEl.textContent = text;
    } else {
      workflowPreviewEl.textContent = text;
    }
  });
});

if (copyBtn && commandEl) {
  copyBtn.addEventListener('click', async () => {
    const text = commandEl.textContent || '';
    try {
      await navigator.clipboard.writeText(text);
      copyBtn.textContent = 'Copied';
      if (feedbackEl) feedbackEl.textContent = 'Command copied to clipboard.';
    } catch {
      copyBtn.textContent = 'Select';
      if (feedbackEl) feedbackEl.textContent = 'Press Ctrl+C to copy.';
    }
    window.setTimeout(() => {
      copyBtn.textContent = 'Copy';
    }, 1800);
  });
}
