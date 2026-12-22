export function setupMatch({$, request, refreshMovies}) {
  let fallback = '', match = '', scan, searchID = 0, folderID = 0, folders;
  let saving = Promise.resolve();
  const tv = () => $('library').value === 'tv';
  const pad = n => String(n).padStart(2, '0');
  const show = () => match || $('tvFolder').value.trim();
  const reuse = () => tv() && $('discModeChoice').value === 'existing';

  async function saveMatch(draft=false) {
    if (!match || !scan || $('discInput').value==='replay' || tv()) return;
    const body={
      folder:match, draft,
      scan:{Label:scan.Disc,Source:$('discType').value,Titles:scan.Titles}
    };
    saving=saving.catch(()=>{}).then(()=>request('/movies/match','POST',body));
    await saving;
    refreshMovies();
  }

  function selection(ids) {
    $('numberedPreview').textContent = ids.map(n => `Title ${pad(n)}.mkv`).join(' · ');
  }

  function destination() {
    const field = $('discNumber');
    const n = +field.value;
    let problem = '';
    if (tv()) {
      const used = folders?.Used[n];
      problem = !folders ? 'Check the available disc numbers first.' :
        !Number.isInteger(n) || n<1 || n>999 ? 'Choose a number from 1 to 999.' :
        used==='queued' ? `Disc ${pad(n)} still has queued jobs.` :
        used==='unavailable' ? `Disc ${pad(n)} is unavailable.` :
        reuse() && !used ? 'Enter an existing disc number to retry.' :
        !reuse() && used ? `Disc ${pad(n)} already exists. Choose another number or select Use existing folder to retry.` : '';
      $('discStatus').textContent = problem || (reuse() ? 'Retry only. Any replacements require separate confirmation.' : `Disc ${pad(n)} is available.`);
      $('discStatus').classList.toggle('error', !!problem);
    }
    field.setCustomValidity(problem);
    const dir = tv() ? `raw/tv/${show()}/Disc ${pad(n)}` : `raw/movie/${match || fallback}`;
    $('destination').value = tv() && !n ? '' : dir;
    $('destination').readOnly = !!match || tv();
    $('finalFolder').textContent = tv() && n ? `Disc ${pad(n)} · ${show()}` : '';
    $('ripCommands').hidden = true;
  }

  async function suggest() {
    const id = ++folderID;
    folders = undefined;
    $('discNumber').value = '';
    $('discModeChoice').value = 'new';
    destination();
    if (!tv() || !show()) return;
    $('discStatus').textContent = 'Checking disc folders…';
    try {
      const result = await request('/disc/folders?folder='+encodeURIComponent(show()));
      if (id !== folderID) return;
      folders = result;
      if (!$('discNumber').value) $('discNumber').value = result.Next || '';
      destination();
    } catch (err) {
      if (id === folderID) $('discStatus').textContent = err.message;
    }
  }

  function clearResults() {
    searchID++;
    $('matches').replaceChildren();
    $('lookupStatus').textContent = '';
    $('search').disabled = false;
  }
  function choose(folder) {
    clearResults();
    match = folder;
    $('matchBox').hidden = !match;
    $('matchName').textContent = folder;
    $('tvDisc').hidden = $('tvDisc').disabled = !tv();
    $('tvFolderBox').hidden = $('tvFolder').disabled = !!match;
    $('tvFolder').value = fallback;
    suggest();
  }
  function reset(folder, currentScan) {
    if (currentScan || !folder) scan=currentScan;
    fallback = folder;
    $('lookup').value = folder.replaceAll('_', ' ');
    choose('');
  }
  $('discNumber').oninput = $('discModeChoice').onchange = destination;
  $('suggestDisc').onclick = $('tvFolder').oninput = suggest;
  function persist() {
    saveMatch(true).catch(err => { $('lookupStatus').textContent=err.message; });
  }
  $('discType').onchange = persist;
  $('unmatch').onclick = () => choose('');
  $('lookup').oninput = clearResults;

  async function search() {
    clearResults();
    const id = searchID;
    const status = $('lookupStatus');
    const type = tv() ? 'series' : 'movie';
    $('search').disabled = true;
    status.textContent = 'Searching OMDb…';
    try {
      const matches = await request('/omdb/search', 'POST', {query:$('lookup').value, type});
      if (id !== searchID) return;
      status.textContent = 'Choose a match to use its folder name.';
      for (const result of matches) {
        const button = document.createElement('button');
        button.type = 'button';
        button.textContent = `${result.Title} (${result.Year}) · ${result.imdbID}`;
        button.onclick = () => { choose(result.Folder); persist(); };
        $('matches').append(button);
      }
    } catch (err) {
      if (id === searchID) status.textContent = err.message === 'enter an OMDb API key' ? 'Add an OMDb API key in Settings to search.' : err.message;
    } finally {
      if (id === searchID) $('search').disabled = false;
    }
  }
  $('search').onclick = search;
  $('lookup').onkeydown = e => {
    if (e.key !== 'Enter') return;
    e.preventDefault();
    search();
  };
  return {reset,selection,saveMatch,choose,persist,suggest,reuse,matched:() => !!match};
}
