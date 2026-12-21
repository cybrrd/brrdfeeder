// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
(() => {
  'use strict';
  const status = document.getElementById('live-status');
  const warning = document.getElementById('connection-warning');
  document.getElementById('local-address').textContent = window.location.host;
  let lastMessage = performance.now();
  const lost = () => { status.hidden = true; warning.hidden = false; };
  document.body.addEventListener('htmx:sseError', lost);
  // The periodic fragment replaces all rows. Keep a reader's selection
  // only while that exact detection is still in the live window.
  let expanded = [];
  let focused;
  document.body.addEventListener('htmx:sseBeforeMessage', () => {
    expanded = Array.from(status.querySelectorAll('details[open]'), row => row.id);
    focused = document.activeElement.closest('details')?.id;
  });
  document.body.addEventListener('htmx:sseMessage', () => {
    for (const id of expanded) {
      const row = document.getElementById(id);
      if (row) row.open = true;
    }
    if (focused) document.getElementById(focused)?.querySelector('summary')?.focus({preventScroll: true});
    lastMessage = performance.now();
    status.hidden = false;
    warning.hidden = true;
  });
  // Recheck when a sleeping/backgrounded browser returns, before trusting old DOM.
  const check = () => { if (performance.now() - lastMessage > 4000) lost(); };
  setInterval(check, 1000);
  document.addEventListener('visibilitychange', check);
  window.addEventListener('pageshow', check);
})();
