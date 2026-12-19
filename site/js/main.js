/* Sokmo · sokmo.io. No libraries, no build step. */
(function () {
  'use strict';

  var motionQuery = window.matchMedia('(prefers-reduced-motion: reduce)');
  function reducedMotion() { return motionQuery.matches; }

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

  /* ---------- The deploy simulator ---------- */

  var run = document.getElementById('run');
  if (!run) { return; }

  var log = document.getElementById('log');
  var simStatus = document.getElementById('sim-status');
  var runButtons = document.querySelectorAll('[data-run]');
  var deployNo = document.getElementById('deploy-no');
  var runSha = document.getElementById('run-sha');
  var runMsg = document.getElementById('run-msg');
  var runBadge = document.getElementById('run-badge');
  var runBadgeText = document.getElementById('run-badge-text');
  var truthDeploy = document.getElementById('truth-deploy');
  var truthDeployText = document.getElementById('truth-deploy-text');
  var truthProd = document.getElementById('truth-prod');
  var truthProdText = document.getElementById('truth-prod-text');
  var rollbackStep = run.querySelector('[data-step="rollback"]');
  var relOld = run.querySelector('.rel-old');

  function step(name) { return run.querySelector('[data-step="' + name + '"]'); }

  // The canonical example from the panel's demo data (database/seeders/demo.rs): b7e21d0 is live,
  // e19c3f4 ("Cache the cart in Redis") fails its /up check and is rolled back.
  var GOOD_RELEASE = 'b7e21d0';
  var BROKEN_RELEASE = 'e19c3f4';
  var GOOD_MESSAGES = ['Show delivery dates on orders', 'Speed up the product search', 'Fix rounding in order totals', 'Add a wishlist page'];
  var BAD_MESSAGES = ['Cache the cart in Redis', 'Move sessions to Redis', 'Call the new tax service at boot'];
  var counter = 42;
  var current = GOOD_RELEASE;
  var running = false;
  var timers = [];
  var clock = 0;

  var badgeIcons = { busy: 'i-rotate', ok: 'i-check-circle', warn: 'i-rotate', bad: 'i-x-circle' };

  function sha() {
    var s = '';
    for (var i = 0; i < 7; i++) { s += '0123456789abcdef'[Math.floor(Math.random() * 16)]; }
    return s;
  }

  function pick(list) { return list[Math.floor(Math.random() * list.length)]; }

  function stamp(seconds) {
    var m = Math.floor(seconds / 60);
    var s = Math.floor(seconds % 60);
    return (m < 10 ? '0' : '') + m + ':' + (s < 10 ? '0' : '') + s;
  }

  function addLog(tag, kind, text) {
    var li = document.createElement('li');
    var time = document.createElement('time');
    time.textContent = stamp(clock);
    var t = document.createElement('span');
    t.className = 't ' + kind;
    t.textContent = tag;
    li.appendChild(time);
    li.appendChild(t);
    li.appendChild(document.createTextNode(' ' + text));
    if (!reducedMotion()) { li.className = 'is-new'; }
    log.appendChild(li);
    log.scrollTop = log.scrollHeight;
  }

  function setStep(name, state, seconds) {
    var el = step(name);
    el.setAttribute('data-state', state);
    if (seconds !== undefined) {
      el.querySelector('.step-time').textContent = seconds.toFixed(1) + ' s';
    }
  }

  function setBadge(tone, text) {
    runBadge.className = 'badge badge-' + tone;
    runBadge.querySelector('use').setAttribute('href', '#' + badgeIcons[tone]);
    runBadgeText.textContent = text;
  }

  function setTruth(el, textEl, tone, text) {
    el.setAttribute('data-tone', tone);
    textEl.textContent = text;
  }

  function start(variant) {
    if (running) { return; }
    running = true;
    timers.forEach(clearTimeout);
    timers = [];
    clock = 0;

    counter += 1;
    var bad = variant === 'bad';
    var next = bad && current === GOOD_RELEASE ? BROKEN_RELEASE : sha();
    var message = next === BROKEN_RELEASE ? 'Cache the cart in Redis' : pick(bad ? BAD_MESSAGES : GOOD_MESSAGES);
    var previous = current;
    var label = '#' + counter;

    deployNo.textContent = 'Deploy ' + label;
    runSha.textContent = next;
    runMsg.textContent = message;
    relOld.textContent = previous;
    log.innerHTML = '';
    run.querySelectorAll('.step').forEach(function (el) {
      el.setAttribute('data-state', 'pending');
      el.querySelector('.step-time').textContent = '';
    });
    rollbackStep.hidden = true;
    runButtons.forEach(function (b) { b.setAttribute('aria-disabled', 'true'); });
    setBadge('busy', 'In progress');
    setTruth(truthDeploy, truthDeployText, 'busy', 'Deploying ' + next);
    setTruth(truthProd, truthProdText, 'ok', 'Up · release ' + previous);
    simStatus.textContent = 'Deploy ' + label + ' of release ' + next + ' started.';

    // [step, seconds it "took", what happens when it starts, what happens when it ends]
    var plan = [
      ['download', 1.2, function () {
        addLog('info', 'info', 'deploy ' + label + ' started · release ' + next + ' from GitHub Actions');
      }, function () {
        addLog('ok', 'ok', 'downloaded artifact → releases/' + next + '/');
      }],
      ['link', 0.1, null, function () { addLog('ok', 'ok', 'linked shared/.env and shared/storage'); }],
      ['migrate', 0.8, null, function () { addLog('ok', 'ok', 'migrate --force'); }],
      ['switch', 0.0, null, function () { addLog('ok', 'ok', 'current → releases/' + next); }],
      ['restart', 2.1, null, function () { addLog('ok', 'ok', 'restarted web, worker'); }],
      ['interrupt', 0.3, null, function () { addLog('ok', 'ok', 'schedule:interrupt'); }]
    ];

    if (bad) {
      plan.push(['check', 30.0, function () {
        addLog('wait', 'warn', 'GET /up → 500, retrying for 30 s');
        setTruth(truthProd, truthProdText, 'bad', 'At risk · release ' + next);
      }, function () {
        addLog('fail', 'bad', '/up did not answer 200 within 30 s');
        setBadge('bad', 'Failing');
        setTruth(truthDeploy, truthDeployText, 'bad', 'Failing ' + next);
        simStatus.textContent = 'The health check failed. Rolling back to ' + previous + '.';
      }, 'fail']);
      plan.push(['rollback', 2.4, function () {
        rollbackStep.hidden = false;
        addLog('back', 'info', 'current → releases/' + previous);
      }, function () {
        addLog('ok', 'ok', 'restarted web, worker · GET /up → 200');
        setBadge('warn', 'Rolled back');
        setTruth(truthDeploy, truthDeployText, 'warn', 'Rolled back');
        setTruth(truthProd, truthProdText, 'ok', 'Up · release ' + previous);
        simStatus.textContent = 'Deploy ' + label + ' rolled back. Production is up on release ' + previous + '.';
      }, 'rolled']);
    } else {
      plan.push(['check', 0.2, null, function () {
        addLog('ok', 'ok', 'GET /up → 200');
        addLog('ok', 'ok', 'deploy ' + label + ' is live · keeping the last 5 releases');
        setBadge('ok', 'Live');
        setTruth(truthDeploy, truthDeployText, 'ok', 'Live');
        setTruth(truthProd, truthProdText, 'ok', 'Up · release ' + next);
        current = next;
        simStatus.textContent = 'Deploy ' + label + ' is live. Production is up on release ' + next + '.';
      }]);
    }

    function finish() {
      runButtons.forEach(function (b) { b.removeAttribute('aria-disabled'); });
      running = false;
    }

    if (reducedMotion()) {
      plan.forEach(function (p) {
        if (p[2]) { p[2](); }
        clock += p[1];
        setStep(p[0], p[4] || 'ok', p[1]);
        p[3]();
      });
      finish();
      return;
    }

    // Real time is compressed: each step shows for a moment, the 30 s health check for about two seconds.
    var at = 0;
    plan.forEach(function (p) {
      var shown = p[0] === 'check' && bad ? 2200 : p[0] === 'rollback' ? 1100 : Math.max(380, p[1] * 420);
      timers.push(setTimeout(function () {
        setStep(p[0], 'running');
        if (p[2]) { p[2](); }
      }, at));
      at += shown;
      timers.push(setTimeout(function () {
        clock += p[1];
        setStep(p[0], p[4] || 'ok', p[1]);
        p[3]();
      }, at));
      at += 120;
    });
    timers.push(setTimeout(finish, at));
  }

  runButtons.forEach(function (button) {
    button.addEventListener('click', function () {
      if (button.getAttribute('aria-disabled') === 'true') { return; }
      start(button.getAttribute('data-run'));
    });
  });
})();
