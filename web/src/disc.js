// The guided flow owns a subscription independent of the global queue.
// The server queues each selected title independently in the chosen order.
import { orderRow, restoreMoveFocus } from './order.js';
export function setupDisc({$, config, request, match, showQueued, showTiming, displayCommand}) {
  const replay = () => $('discInput').value === 'replay';
  let drive, folder, activeID, scanID, running = false;
  let movieFolder = '';

  function message(text, error = false) {
    $('discNotice').textContent = text;
    $('discNotice').classList.toggle('error', error);
  }

  function reset() {
    match.reset('');
    $('moreTitles').hidden = true;
    $('selection').hidden = $('selection').disabled = true;
    $('drives').hidden = true;
    scannedTitles = {};
    $('titles').replaceChildren();
    syncChecked();
    $('scanDisc').textContent = replay() ? 'Scan example disc' : 'Scan disc';
    $('openTray').hidden = $('ejectDisc').hidden = replay() || !config.canEjectDisc;
    $('modeHelp').textContent = replay()
      ? 'Try the whole flow with recorded logs. No drive access or file writes.' +
        (config.live ? '' : ' Start the server with ENABLE_MAKEMKV=1 to use a real drive.')
      : 'Insert a DVD or Blu-ray. Scanning finds the drive and lists the titles. You choose what to rip.';
    message('');
  }

  $('discInput').onchange = () => { movieFolder=''; reset(); };
  $('moreTitles').onclick = () => {
    $('selection').hidden = $('selection').disabled = !$('selection').hidden;
    $('moreTitles').textContent = $('selection').hidden ? 'Choose more titles' : 'Hide title selection';
    if (!$('selection').hidden && $('library').value==='tv') match.suggest();
  };

  function follow(id) {
    return new Promise((resolve, reject) => {
      const events = new EventSource('/progress?taskID=' + id);
      events.addEventListener('progress', event => {
        const state = JSON.parse(event.data);
        const m = state.MakeMKV;
        $('operationBar').value = state.Percent;
        showTiming($('operationTiming'), state);
        $('operationText').textContent = [
          m?.TitleID != null ? `Title ${m.TitleID}` : '',
          m?.CurrentName || m?.TotalName || state.Status,
          state.Percent.toFixed(0) + '%',
        ].filter(Boolean).join(' · ');
        if (!state.Finished) return;
        events.close();
        if (state.Status === 'completed') resolve(m);
        else reject(Error(state.ErrMsg || `Job #${id} ${state.Status}.`));
      });
      events.onerror = () => {
        if (events.readyState === EventSource.CLOSED) {
          reject(Error(`Lost connection to job #${id}. Check Queue before retrying.`));
        } else {
          $('operationText').textContent = `Reconnecting to job #${id}…`;
        }
      };
    });
  }

  async function run(spec, label) {
    $('operationName').textContent = label;
    $('operationBar').value = 0;
    showTiming($('operationTiming'));
    $('operationText').textContent = 'Submitting…';
    $('stopDisc').disabled = true;
    $('operation').hidden = false;
    const {taskID} = await request('/queue', 'POST', spec);
    activeID = taskID;
    $('stopDisc').disabled = false;
    showQueued(taskID);
    return follow(taskID);
  }

  $('stopDisc').onclick = async () => {
    const id = activeID;
    $('stopDisc').disabled = true;
    try { await request('/tasks/' + id, 'DELETE'); }
    catch (err) {
      if (id === activeID) {
        message(err.message, true);
        $('stopDisc').disabled = false;
      }
    }
  };

  async function perform(fn) {
    if (running) return;
    running = true;
    $('scanOptions').disabled = $('selection').disabled = true;
    message('');
    try { await fn(); }
    catch (err) { message(err.message, true); }
    finally {
      running = false;
      activeID = undefined;
      $('operation').hidden = true;
      showTiming($('operationTiming'));
      $('scanOptions').disabled = false;
      $('selection').disabled = $('selection').hidden;
    }
  }

  $('scanDisc').onclick = () => perform(async () => {
    reset();
    const result = await run({tool:'makemkv', action:'drives', replay:replay()}, 'Finding a disc');
    const drives = Object.entries(result?.Drives || {});
    if (!drives.length) throw Error('No optical drive found. Connect a drive and scan again.');
    const loaded = drives.filter(([id]) => result.DiscLabels?.[id]);
    if (loaded.length === 1) return scan(+loaded[0][0]);
    if (drives.length === 1) return scan(+drives[0][0]);
    $('drives').hidden = false;
    $('drives').replaceChildren();
    const prompt = document.createElement('p');
    prompt.textContent = 'Choose the drive to scan:';
    $('drives').append(prompt);
    for (const [id, name] of drives) {
      const button = document.createElement('button');
      button.type = 'button';
      button.textContent = `Drive ${id} · ${name}`;
      button.onclick = () => perform(() => scan(+id));
      $('drives').append(button);
    }
  });

  const operateTray = (url, pending, done) => perform(async () => {
    if (replay() || !config.canEjectDisc) return;
    message(pending);
    await request(url, 'POST');
    drive = folder = undefined;
    reset();
    message(done);
  });
  $('ejectDisc').onclick = () => operateTray('/disc/eject', 'Ejecting disc…', 'Eject command completed.');
  $('openTray').onclick = () => operateTray('/disc/open-tray', 'Opening empty tray…', 'Tray-open command completed.');

  const duration = value => value.split(':').reduce((s, n) => 60 * s + Number(n), 0) || 0;
  let scannedTitles = {}, ripOrder = [];
  function syncChecked() {
    const checked = new Set(Array.from($('titles').querySelectorAll(':checked'), box => +box.value));
    // Keep manual moves and append only newly checked titles in disc order.
    ripOrder = ripOrder.filter(id => checked.delete(id));
    ripOrder.push(...checked);
    drawOrder();
  }
  function drawOrder() {
    $('ripOrder').replaceChildren(...ripOrder.map((id,i) => {
      const title = scannedTitles[id];
      const summary = document.createElement('strong');
      summary.textContent = `Title ${id} · ${title.Duration || '—'}`;
      if (title.Name) {
        const name = document.createElement('small');
        name.textContent = title.Name;
        summary.append(name);
      }
      return orderRow(summary, `title ${id}`, i, ripOrder.length, moveTitle);
    }));
    selectionChanged();
  }
  function moveTitle(from,to,direction) {
    const [id] = ripOrder.splice(from,1);
    ripOrder.splice(to,0,id);
    drawOrder();
    restoreMoveFocus($('ripOrder'), `title ${id}`, direction);
  }

  async function scan(id) {
    drive = id;
    const m = await run({tool:'makemkv', action:'info', drive, replay:replay()}, `Scanning titles on drive ${drive}`);
    const titles = Object.entries(m?.Titles || {}).sort(([a],[b]) => a - b);
    if (!titles.length) throw Error('No titles found. Check the disc and scan again.');
    scannedTitles = m.Titles;
    scanID = activeID;
    $('drives').hidden = true;
    $('scanDisc').textContent = 'Scan again';
    $('discName').textContent = m.Disc || `Disc in drive ${drive}`;
    $('discDetails').textContent = [m.DiscType, `Drive ${drive}`, `${titles.length} titles`].filter(Boolean).join(' · ');
    $('discType').value = /dvd/i.test(m.DiscType) ? 'dvd' : /blu-?ray|\bbd\b/i.test(m.DiscType) ? 'bd' : '';
    folder = m.Disc.replace(/[\\/:*?"<>|\x00-\x1f]/g, '-').trim().replace(/^\.+|\.+$/g, '') || `Disc ${drive}`;
    if (movieFolder && !replay()) $('library').value='movie';
    match.reset(folder,m);
    if (movieFolder && !replay()) {
      match.choose(movieFolder);
      match.persist();
      movieFolder='';
    }
    $('titles').replaceChildren();
    const longest = Math.max(...titles.map(([,t]) => duration(t.Duration)));
    for (const [key,t] of titles) {
      const row = document.createElement('label');
      const box = document.createElement('input');
      box.type = 'checkbox';
      box.value = key;
      box.dataset.longest = String(longest > 0 && duration(t.Duration) === longest);
      const name = document.createElement('span');
      name.textContent = t.Name || `Title ${key}`;
      const details = document.createElement('small');
      details.textContent = [
        `Title ${key}`, t.Size, t.Chapters && `${t.Chapters} chapters`,
        box.dataset.longest === 'true' ? 'Longest' : '',
      ].filter(Boolean).join(' · ');
      name.append(details);
      const time = document.createElement('b');
      time.textContent = t.Duration || '—';
      row.append(box, name, time);
      $('titles').append(row);
    }
    $('longest').disabled = !longest;
    $('selection').hidden = false;
    $('titles').scrollTop = 0;
    syncChecked();
  }

  function selectionChanged() {
    const n = ripOrder.length;
    const count = `${n} title${n === 1 ? '' : 's'}`;
    $('selectedCount').textContent = n > 1 ? `${count} selected. Drag or use the arrows to set the queue order, top to bottom.` :
      n ? '1 title selected.' : 'Choose one or more titles above.';
    $('ripSelected').textContent = (replay() ? 'Queue simulation' : 'Queue rip') + (n ? ` · ${count}` : '');
    $('ripSelected').disabled = $('ripPreview').disabled = !n;
    match.selection(ripOrder);
    $('ripCommands').hidden = true;
    message('');
  }
  for (const mode of ['all','none','longest']) {
    $(mode).onclick = () => {
      for (const box of $('titles').querySelectorAll('input')) {
        box.checked = mode === 'all' || (mode === 'longest' && box.dataset.longest === 'true');
      }
      syncChecked();
    };
  }
  $('selection').oninput = event => event.target.closest('#titles') ? syncChecked() : selectionChanged();
  $('library').onchange = () => match.reset(folder);

  function rip(preview) {
    const titles = [...ripOrder];
    if (!titles.length || !$('guided').reportValidity()) return;
    const spec = {tool:'makemkv', action:'rip', drive, titles, replay:replay(),
      output:$('destination').value, source:$('discType').value, numbered:true, scanID, reuseDisc:match.reuse()};
    perform(async () => {
      const plan = preview || !spec.replay ? await request('/preview', 'POST', spec) : null;
      const existing = plan?.Existing || [];
      const incomplete = plan?.Incomplete || [];
      const cleanup = incomplete.length ? `\n\nPermanently delete these incomplete copies when each retry starts, even if the retry fails:\n${incomplete.join('\n')}` : '';
      if (preview) {
        $('ripCommands').textContent = (plan.Commands || [plan.Command]).map(displayCommand).join('\n\n');
        if (plan.Targets) $('ripCommands').textContent += '\n\nFinal files:\n' + plan.Targets.join('\n');
        if (existing.length) $('ripCommands').textContent += '\n\nAlready on disk (replacement requires confirmation):\n' + existing.join('\n');
        $('ripCommands').textContent += cleanup;
        $('ripCommands').hidden = false;
        return;
      }
      if (!spec.replay) {
        const prompt = `Rip ${$('discName').textContent} from drive ${drive}?\nTitles: ${titles.join(', ')}\n${spec.reuseDisc?'Reuse existing folder':'Save to'}: ${spec.output}`;
        if (!confirm(prompt)) return;
        if (existing.length || incomplete.length) {
          const replace = existing.length ? `Overwrite these files after each successful rip:\n${existing.join('\n')}` : '';
          if (!confirm(replace + cleanup + '\n\nCancel to keep these files and edit your selection.')) return;
          spec.replace = [...existing, ...incomplete];
          spec.replaceRevisions = plan.Revisions;
        }
      }
      const {taskIDs} = await request('/queue', 'POST', spec);
      showQueued(taskIDs[0]);
      const jobByTitle = new Map(titles.map((title,i) => [title,taskIDs[i]]));
      for (const box of $('titles').querySelectorAll(':checked')) {
        box.checked = false;
        const details = box.closest('label').querySelector('small');
        let tag = details.querySelector('span');
        if (!tag) tag = details.appendChild(document.createElement('span'));
        tag.textContent = ` · Job #${jobByTitle.get(+box.value)}`;
      }
      syncChecked();
      const summary = taskIDs.length === 1 ? `Queued job #${taskIDs[0]}.` :
        `Queued ${taskIDs.length} individual jobs. Drag waiting titles in Queue to change their order.`;
      message(summary +
        (spec.replay ? ' Simulation only.' : ' Keep the disc inserted until all jobs finish.'));
      if (match.matched() && !spec.replay) {
        $('selection').hidden = true;
        $('moreTitles').hidden = false;
        $('moreTitles').textContent = 'Choose more titles';
        window.scrollTo(0,0);
        try { await match.saveMatch(); }
        catch (err) { message(`${summary} Could not save the movie scan: ${err.message}`, true); }
      }
    });
  }
  $('ripPreview').onclick = () => rip(true);
  $('guided').onsubmit = event => { event.preventDefault(); rip(false); };
  $('discInput').querySelector('[value=live]').disabled = !config.live;
  $('discInput').value = config.live ? 'live' : 'replay';
  $('scanOptions').disabled = false;
  reset();
  return name => {
    if (running) return;
    movieFolder=config.live?name:'';
    if (config.live) $('discInput').value='live';
    reset();
    message(config.live ? `Scan the disc for ${name}. Check the match before queueing.` : 'Live MakeMKV is disabled. Only recorded examples are available.');
  };
}
