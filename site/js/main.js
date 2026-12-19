/* Sokmo · sokmo.io. No libraries, no build step. */
(function () {
  'use strict';

  document.documentElement.classList.add('js');

  var motionQuery = window.matchMedia('(prefers-reduced-motion: reduce)');
  function reducedMotion() { return motionQuery.matches; }

  /* ---------- Oyen's head: eyes follow the cursor, naps after 7 s ---------- */

  var mainHead = document.querySelector('.meet .oyen-head');
  var peek = document.querySelector('.peek');
  if (mainHead && peek) {
    var clone = mainHead.cloneNode(true);
    clone.removeAttribute('role');
    clone.removeAttribute('aria-labelledby');
    var cloneTitle = clone.querySelector('title');
    if (cloneTitle) { cloneTitle.remove(); }
    clone.setAttribute('aria-hidden', 'true');
    clone.setAttribute('focusable', 'false');
    peek.appendChild(clone);
  }

  var heads = Array.prototype.slice.call(document.querySelectorAll('.oyen-head'));
  var MAX_LOOK = 6.5; // viewBox units the pupil may travel
  var SLEEP_AFTER = 7000;
  var pointer = null;
  var frame = 0;
  var sleepTimer = 0;
  var blinkTimer = 0;

  function lookAt() {
    frame = 0;
    if (!pointer) { return; }
    heads.forEach(function (svg) {
      var box = svg.getBoundingClientRect();
      if (box.bottom < -200 || box.top > window.innerHeight + 200) { return; }
      var scale = box.width / 240;
      svg.querySelectorAll('.eye').forEach(function (eye) {
        var cx = box.left + Number(eye.getAttribute('data-cx')) * scale;
        var cy = box.top + Number(eye.getAttribute('data-cy')) * scale;
        var dx = pointer.x - cx;
        var dy = pointer.y - cy;
        var dist = Math.sqrt(dx * dx + dy * dy) || 1;
        var reach = Math.min(dist / 140, 1) * MAX_LOOK;
        var x = (dx / dist) * reach;
        var y = (dy / dist) * reach * 0.85;
        eye.querySelector('.pupil').setAttribute('transform', 'translate(' + x.toFixed(2) + ' ' + y.toFixed(2) + ')');
      });
    });
  }

  function wake() {
    heads.forEach(function (svg) { svg.classList.remove('is-asleep'); });
    clearTimeout(sleepTimer);
    sleepTimer = setTimeout(function () {
      heads.forEach(function (svg) { svg.classList.add('is-asleep'); });
    }, SLEEP_AFTER);
  }

  function blink() {
    heads.forEach(function (svg) {
      if (svg.classList.contains('is-asleep')) { return; }
      svg.classList.add('is-blinking');
      setTimeout(function () { svg.classList.remove('is-blinking'); }, 140);
    });
    blinkTimer = setTimeout(blink, 2800 + Math.random() * 3200);
  }

  function onPointer(event) {
    pointer = { x: event.clientX, y: event.clientY };
    if (!frame) { frame = requestAnimationFrame(lookAt); }
    wake();
  }

  function onScroll() {
    wake();
    if (pointer && !frame) { frame = requestAnimationFrame(lookAt); }
  }

  function startHeads() {
    window.addEventListener('pointermove', onPointer, { passive: true });
    window.addEventListener('pointerdown', onPointer, { passive: true });
    window.addEventListener('scroll', onScroll, { passive: true });
    window.addEventListener('keydown', wake);
    wake();
    blinkTimer = setTimeout(blink, 2400);
  }

  function stopHeads() {
    window.removeEventListener('pointermove', onPointer);
    window.removeEventListener('pointerdown', onPointer);
    window.removeEventListener('scroll', onScroll);
    window.removeEventListener('keydown', wake);
    clearTimeout(sleepTimer);
    clearTimeout(blinkTimer);
    heads.forEach(function (svg) {
      svg.classList.remove('is-asleep', 'is-blinking');
      svg.querySelectorAll('.pupil').forEach(function (p) { p.removeAttribute('transform'); });
    });
  }

  var hint = document.querySelector('.meet-hint');
  if (hint && window.matchMedia('(pointer: coarse)').matches) {
    hint.textContent = 'Tap around the page; he is watching. Leave him for 7 seconds and he naps.';
  }

  if (heads.length && !reducedMotion()) { startHeads(); }
  motionQuery.addEventListener && motionQuery.addEventListener('change', function () {
    if (reducedMotion()) { stopHeads(); } else { startHeads(); }
  });

  /* ---------- Scroll reveal ---------- */

  var revealables = document.querySelectorAll('[data-reveal]');
  if ('IntersectionObserver' in window && !reducedMotion()) {
    var groups = new Map();
    revealables.forEach(function (el) {
      var parent = el.parentElement;
      var index = groups.get(parent) || 0;
      el.style.setProperty('--delay', (index * 60) + 'ms');
      groups.set(parent, index + 1);
    });
    var observer = new IntersectionObserver(function (entries) {
      entries.forEach(function (entry) {
        if (entry.isIntersecting) {
          entry.target.classList.add('is-in');
          observer.unobserve(entry.target);
        }
      });
    }, { rootMargin: '0px 0px -8% 0px', threshold: 0.12 });
    revealables.forEach(function (el) { observer.observe(el); });
  } else {
    revealables.forEach(function (el) { el.classList.add('is-in'); });
  }

  /* ---------- Scroll boxes: a tab stop only while they actually scroll ---------- */

  var scrollBoxes = document.querySelectorAll('[data-scroll-box]');
  function updateScrollBoxes() {
    scrollBoxes.forEach(function (box) {
      var scrolls = box.scrollHeight > box.clientHeight + 1 || box.scrollWidth > box.clientWidth + 1;
      if (scrolls) { box.setAttribute('tabindex', '0'); } else { box.removeAttribute('tabindex'); }
    });
  }
  updateScrollBoxes();
  window.addEventListener('resize', updateScrollBoxes, { passive: true });
  if (document.fonts && document.fonts.ready) { document.fonts.ready.then(updateScrollBoxes); }

  /* ---------- The deploy comic ---------- */

  var comic = document.getElementById('comic');
  if (!comic) { return; }

  var panels = comic.querySelectorAll('.panel');
  var log = document.getElementById('log');
  var simStatus = document.getElementById('sim-status');
  var runButtons = document.querySelectorAll('[data-run]');
  var deployNo = document.getElementById('deploy-no');
  var truthDeploy = document.getElementById('truth-deploy');
  var truthDeployText = document.getElementById('truth-deploy-text');
  var truthDeployIcon = document.getElementById('truth-deploy-icon');
  var truthProdText = document.getElementById('truth-prod-text');

  // The canonical example from the panel's demo data (database/seeders/demo.rs): b7e21d0 is live,
  // e19c3f4 fails its /up check and is rolled back.
  var GOOD_RELEASE = 'b7e21d0';
  var BROKEN_RELEASE = 'e19c3f4';
  var counter = 42;
  var current = GOOD_RELEASE;
  var running = false;
  var timers = [];

  function sha() {
    var s = '';
    for (var i = 0; i < 7; i++) { s += '0123456789abcdef'[Math.floor(Math.random() * 16)]; }
    return s;
  }

  function setVariant(variant) {
    comic.setAttribute('data-variant', variant);
    comic.querySelectorAll('[data-variant]').forEach(function (el) {
      el.hidden = el.getAttribute('data-variant') !== variant;
    });
  }

  function setReleaseNames(newRel, oldRel) {
    comic.querySelectorAll('.rel-new').forEach(function (el) {
      el.textContent = el.textContent.indexOf('releases/') === 0 ? 'releases/' + newRel + '/' : newRel;
    });
    comic.querySelectorAll('.rel-old').forEach(function (el) { el.textContent = oldRel; });
  }

  function addLog(tag, kind, text) {
    var li = document.createElement('li');
    var t = document.createElement('span');
    t.className = 't ' + kind;
    t.textContent = tag;
    li.appendChild(t);
    li.appendChild(document.createTextNode(' ' + text));
    if (!reducedMotion()) { li.className = 'is-new'; }
    log.appendChild(li);
    log.scrollTop = log.scrollHeight;
    updateScrollBoxes();
  }

  function setTruth(tone, icon, text) {
    truthDeploy.setAttribute('data-tone', tone);
    truthDeployIcon.src = 'images/icon-' + icon + '.webp';
    truthDeployText.textContent = text;
  }

  function panelState(index, states) {
    var panel = panels[index];
    panel.classList.remove('is-active');
    states.forEach(function (s) { panel.classList.add(s); });
    if (states.indexOf('is-active') !== -1 && !reducedMotion()) {
      var box = panel.getBoundingClientRect();
      if (box.top < 70 || box.bottom > window.innerHeight) {
        panel.scrollIntoView({ block: 'center', behavior: 'smooth' });
      }
    }
  }

  function run(variant) {
    if (running) { return; }
    running = true;
    timers.forEach(clearTimeout);
    timers = [];

    counter += 1;
    var next = variant === 'bad' && current === GOOD_RELEASE ? BROKEN_RELEASE : sha();
    var previous = current;
    var label = '#' + counter;

    setVariant(variant);
    setReleaseNames(next, previous);
    deployNo.textContent = label;
    log.innerHTML = '';
    panels.forEach(function (p) { p.classList.remove('is-active', 'is-done', 'is-fail', 'is-rescue', 'is-good'); });
    comic.classList.add('is-running');
    runButtons.forEach(function (b) { b.setAttribute('aria-disabled', 'true'); });
    setTruth('busy', 'badge-deploying', 'Deploying ' + next);
    truthProdText.textContent = 'Up · release ' + previous;
    simStatus.textContent = 'Deploy ' + label + ' started.';

    var steps = [
      function () {
        panelState(0, ['is-active']);
        addLog('info', 'info', 'deploy ' + label + ' started · release ' + next + ' from GitHub Actions');
        addLog('ok', 'ok', 'downloaded artifact → releases/' + next + '/');
        addLog('ok', 'ok', 'linked shared/.env and shared/storage');
        addLog('ok', 'ok', 'migrate --force');
      },
      function () {
        panelState(0, ['is-done']);
        panelState(1, ['is-active']);
        addLog('ok', 'ok', 'current → releases/' + next);
        addLog('ok', 'ok', 'restarted web, worker · schedule:interrupt');
      },
      function () {
        panelState(1, ['is-done']);
        if (variant === 'good') {
          panelState(2, ['is-active', 'is-good']);
          addLog('ok', 'ok', 'GET /up → 200');
          truthProdText.textContent = 'Up · release ' + next;
        } else {
          panelState(2, ['is-active', 'is-fail']);
          addLog('wait', 'warn', 'GET /up → 500, retrying for 30 s');
          addLog('fail', 'bad', '/up did not answer 200 within 30 s');
          setTruth('bad', 'badge-failed', 'Failing ' + next);
          truthProdText.textContent = 'At risk · release ' + next;
          simStatus.textContent = 'The health check failed. Oyen is rolling back.';
        }
      },
      function () {
        panelState(2, ['is-done']);
        if (variant === 'good') {
          panelState(3, ['is-active', 'is-good']);
          addLog('ok', 'ok', 'deploy ' + label + ' is live · keeping the last 5 releases');
          setTruth('ok', 'badge-up', 'Live');
          truthProdText.textContent = 'Up · release ' + next;
          current = next;
          simStatus.textContent = 'Deploy ' + label + ' is live. Production is up on release ' + next + '.';
        } else {
          panelState(3, ['is-active', 'is-rescue']);
          addLog('back', 'info', 'current → releases/' + previous);
          addLog('ok', 'ok', 'restarted web, worker · GET /up → 200');
          setTruth('warn', 'badge-rolledback', 'Rolled back');
          truthProdText.textContent = 'Up · release ' + previous;
          simStatus.textContent = 'Deploy ' + label + ' rolled back. Production is up on release ' + previous + '.';
        }
      },
      function () {
        panelState(3, ['is-done']);
        comic.classList.remove('is-running');
        runButtons.forEach(function (b) { b.removeAttribute('aria-disabled'); });
        running = false;
      }
    ];

    if (reducedMotion()) {
      steps.forEach(function (step) { step(); });
      return;
    }

    var delay = 0;
    var gaps = [0, 1100, 1100, 1500, 1300];
    steps.forEach(function (step, i) {
      delay += gaps[i];
      timers.push(setTimeout(step, delay));
    });

  }

  runButtons.forEach(function (button) {
    button.addEventListener('click', function () { run(button.getAttribute('data-run')); });
  });
})();
