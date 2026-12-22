import {setupDisc} from './disc.js';
import {setupMatch} from './match.js';
import {setupAudioPicker} from './audio-picker.js';
import {request, clockTime, bytes} from './media';

// Mount the original forms once to keep a scan and encode draft alive
// while the operator visits the dashboard or queue.
export function setupWorkflows(config, showQueued, navigate, refreshMovies, lookupFile) {
const $ = id => document.getElementById(id);
const match = setupMatch({$, request, refreshMovies});
const audio = setupAudioPicker($);
let disc = false, busy = false, manual = false;
const paths = {encode: '', disc: ''};
let suggested = '';
let probeID=0;
let duration=0, customBitrate=false;
const rawMovies = 'raw/movie';

function notify(message, error = false) {
  $('notice').textContent = message;
  $('notice').classList.toggle('error', error);
}

function outputWithTag(output, tag) {
  return tag ? output.replace(/\.mp4$/i, extension => ` - ${tag}${extension}`) : output;
}

function update() {
  $('discMode').hidden = !disc;
  $('guided').hidden = !disc || manual;
  $('controls').hidden = disc && !manual;
  $('discHeading').textContent = manual ? 'Individual commands' : 'Rip a disc';
  $('toggleManual').textContent = manual ? 'Guided rip' : 'Individual commands';
  const rip = disc && $('action').value === 'rip';
  $('video').disabled = $('video').hidden = disc;
  $('settings').disabled = $('settings').hidden = disc;
  $('mkv').disabled = $('mkv').hidden = !disc;
  $('heightBox').hidden = $('height').disabled = disc;
  $('drive').disabled = $('action').value === 'drives';
  $('outputBox').hidden = $('output').disabled = $('sourceBox').hidden = disc && !rip;
  $('output').required = !disc || (rip && !$('replay').checked);
  $('titleBox').hidden = $('title').disabled = !rip;
  const tag = $('encodeTag').value.trim();
  $('encodeTagBox').hidden = $('encodeTag').disabled = disc;
  $('encodeTag').setCustomValidity(/[/\\:*?"<>|\x00-\x1f\x7f]/.test(tag) || tag.includes(' - ')
    ? 'Enter a short tag without filename separators.' : '');
  $('outLabel').textContent = rip ? 'New destination folder' : tag ? 'Output file · MP4 (before tag)' : 'Output file · MP4';
  const taggedOutput = $('taggedOutput');
  taggedOutput.hidden = !tag || !/\.mp4$/i.test($('output').value);
  taggedOutput.textContent = taggedOutput.hidden ? '' : `Final filename: ${outputWithTag($('output').value, tag).split('/').at(-1)}`;
  $('output').placeholder = rip ? ($('replay').checked ? 'raw/example' : 'raw/movie/Title') : 'compressed/movie/Title/movie.mp4';
  const dvd = $('source').value === 'dvd';
  const twoPass = $('rateControl').value === 'two-pass';
  $('crf').placeholder = dvd ? '20' : '18';
  $('crfBox').hidden = $('crf').disabled = twoPass;
  const bitrate = $('videoMbps');
  $('bitrateHelp').hidden = $('bitrateBox').hidden = bitrate.disabled = !twoPass;
  bitrate.max = $('level').checked ? '50' : '100';
  if (!customBitrate) bitrate.value = dvd ? '2' : '10';
  const estimate = duration && bitrate.validity.valid && bitrate.valueAsNumber > 0
    ? ` Estimated video size: ${bytes(duration * bitrate.valueAsNumber * 1e6 / 8)}, excluding audio.` : '';
  $('bitrateHelp').textContent = 'Pass 1 analyzes the video. Pass 2 creates the MP4.' + estimate;
  $('safety').textContent = $('replay').checked
    ? 'Sample progress only. Drive and title settings apply to the command preview. No files are written.'
    : 'Live operation on the server’s optical drive. Ripping requires a new folder.';
  $('queue').textContent = !disc ? twoPass ? 'Queue two-pass encode' : 'Queue encode' : $('replay').checked ? 'Replay log' : 'Queue live job';
  $('preview').disabled = $('queue').disabled = busy || !config || (!disc && !audio.ready());
}
$('toggleManual').onclick = () => navigate(manual ? 'disc' : 'manual');
$('videoMbps').oninput = () => { customBitrate=true; };
$('controls').oninput = () => {
  $('cmd').hidden = true;
  notify('');
  update();
};
$('input').oninput = () => {
  probeID++;
  duration=0;
  if (!$('output').value || $('output').value === suggested) {
    const input = $('input').value;
    const path = input.replace(/\.[^./]+$/, '') + '.mp4';
    suggested = !input ? '' : path.startsWith('raw/') ? 'compressed/' + path.slice(4) : 'compressed/' + path;
    $('output').value = suggested;
  }
  audio.reset();
  $('media').textContent = 'Inspect to see video details and choose a soundtrack.';
};
async function browse(dir) {
  const picker = $('picker');
  picker.hidden = false;
  picker.textContent = 'Loading /' + dir + '…';
  try {
    const data = await request('/files?dir=' + encodeURIComponent(dir));
    picker.replaceChildren('/' + dir);
    function entry(text, action) {
      const button = document.createElement('button');
      button.type = 'button';
      button.textContent = text;
      button.onclick = action;
      picker.append(button);
    }
    const relative = name => dir ? dir + '/' + name : name;
    if (dir !== rawMovies) entry('↑ Parent folder', () => browse(dir.slice(0, dir.lastIndexOf('/'))));
    for (const name of data.Folders || []) entry(name + '/', () => browse(relative(name)));
    for (const name of data.Files || []) entry(name, () => {
      picker.hidden = true;
      $('input').value = relative(name);
      $('input').dispatchEvent(new Event('input', {bubbles:true}));
      $('probe').click();
    });
    if (!data.Files?.length && !data.Folders?.length) picker.append(' · No media found');
  } catch (err) {
    picker.textContent = `Cannot browse /${dir}. ${err.message.trim()} Enter a path below to choose a file directly.`;
  }
}
$('browse').onclick = () => {
  if ($('picker').hidden) browse(rawMovies);
  else $('picker').hidden = true;
};
async function inspect(options) {
  const input = $('input').value;
  const id=++probeID;
  try {
    const m = await request('/probe?input=' + encodeURIComponent(input));
    if (id!==probeID || disc || $('input').value !== input) return;
    const v = m.Video;
    duration=m.Duration;
    $('media').textContent = `${v.codec_name} · ${v.Width}×${v.Height} · SAR ${v.sample_aspect_ratio} · ${v.field_order || 'unknown field order'} · ${m.Duration.toFixed(1)} s`;
    audio.inspect(input,m,options);
    notify('');
  } catch (err) {
    if (id!==probeID || disc || $('input').value!==input) return;
    audio.reset();
    notify(err.message, true);
  } finally { update(); }
}
$('probe').onclick = () => inspect();

function payload() {
  const common = {source: $('source').value, output: $('output').value};
  if (disc) return {
    ...common, tool:'makemkv', action:$('action').value, replay:$('replay').checked,
    drive:+$('drive').value, title:$('title').value === '' ? null : +$('title').value,
  };
  const rateControl=$('rateControl').value;
  return {
    ...common, tool:'ffmpeg', input:$('input').value, height:+$('height').value,
    versionTag:$('encodeTag').value.trim(),
    rateControl, ...(rateControl==='two-pass'
      ? {videoKbps:Math.round($('videoMbps').valueAsNumber*1000)}
      : {crf:$('crf').value ? +$('crf').value : null}),
    preset:$('preset').value, tune:$('tune').value,
    deinterlace:$('deinterlace').value, parity:$('parity').value, ...audio.options(),
    detectCrop:$('crop').checked, overwrite:$('overwrite').checked, level41:$('level').checked,
  };
}

function displayCommand(args) {
  return args.map(a => /^[\w:./=-]+$/.test(a) ? a : `'${a.replaceAll("'", "'\\''")}'`).join(' ');
}

async function submit(preview) {
  if (busy || (!disc && !audio.ready()) || !$('controls').reportValidity()) return;
  const spec = payload();
  if (!preview && spec.overwrite && !confirm(`Allow replacement of ${outputWithTag(spec.output, spec.versionTag)}?`)) return;
  if (!preview && disc && !spec.replay && !confirm('Run MakeMKV on the server drive?')) return;
  busy = true;
  update();
  notify('Preparing command…');
  try {
    const result = await request(preview ? '/preview' : '/queue', 'POST', spec);
    if (preview) {
      $('cmd').textContent = spec.rateControl==='two-pass'
        ? result.Commands.map((args,i)=>`# Pass ${i+1} of 2\n${displayCommand(args)}`).join('\n\n')
        : displayCommand(result.Command);
      $('cmd').hidden = false;
      notify('Command preview · no job submitted');
    } else {
      notify(`Queued job #${result.taskID}`);
      showQueued(result.taskID);
    }
  } catch (err) { notify(err.message, true); }
  finally { busy = false; update(); }
}
$('preview').onclick = () => submit(true);
$('controls').onsubmit = event => { event.preventDefault(); submit(false); };

// Advance server snapshots locally between progress events, even when the
// encoder is silent. Browser and server wall clocks need not agree.
function showTiming(el, state) {
  delete el.tick;
  el.textContent = '';
  if (!state || state.Status === 'queued' || state.ElapsedSeconds == null ||
      (state.Finished && !state.ElapsedSeconds)) return;
  const received = performance.now();
  function update() {
    const delta = state.Finished ? 0 : (performance.now() - received)/1000;
    let text = `Elapsed ${clockTime(state.ElapsedSeconds + delta)}`;
    if (state.Status === 'running') {
      const left = state.RemainingSeconds - delta;
      text += ` · Est. remaining ${left > 0 ? clockTime(Math.ceil(left)) : '—'}`;
    }
    el.textContent = text;
  }
  update();
  if (!state.Finished) el.tick = update;
}
setInterval(() => $('operationTiming').tick?.(), 1000);
for (const p of config.presets) $('preset').add(new Option(p,p));
for (const t of config.tunes) $('tune').add(new Option(t,t));
$('preset').value = 'slow';
$('replay').disabled = !config.live;
const selectMovie = setupDisc({$, config, request, match, showQueued, showTiming, displayCommand});
return (page, path) => {
  if (page!=='encode') audio.stop();
  if (!['disc','encode','manual'].includes(page)) return;
  if (manual !== (page === 'manual')) {
    $('cmd').hidden = true;
    notify('');
  }
  paths[disc ? 'disc' : 'encode'] = $('output').value;
  manual = page === 'manual';
  disc = manual || page === 'disc';
  $('output').value = paths[disc ? 'disc' : 'encode'];
  update();
  if (page === 'disc' && path) selectMovie(path);
  if (page === 'encode' && path) {
    const file = lookupFile(path);
    const options = file?.Options ?? (file ? {} : null);
    $('rateControl').value = options?.RateControl || 'crf';
    customBitrate = !!options?.VideoKbps;
    if (customBitrate) $('videoMbps').value = String(options.VideoKbps/1000);
    $('crf').value = options?.CRF ?? '';
    if (file) $('source').value = options.Source || file.Source || 'dvd';
    if (options) {
      $('height').value = options.Height || '';
      $('preset').value = options.Preset || 'slow';
      $('tune').value = options.Tune || '';
      $('deinterlace').value = options.Deinterlace || 'auto';
      $('parity').value = options.Parity || 'auto';
      $('crop').checked = options.DetectCrop;
      $('level').checked = options.Level41;
    }
    $('output').value = '';
    $('encodeTag').value = '';
    $('overwrite').checked = false;
    $('picker').hidden = true;
    $('input').value = path;
    $('input').dispatchEvent(new Event('input', {bubbles:true}));
    if (file?.Output) {
      const tag = file.VersionTag || '';
      const extension = file.Output.match(/\.mp4$/i)?.[0] || '';
      const suffix = ` - ${tag}${extension}`;
      const tagged = tag && extension && file.Output.endsWith(suffix);
      $('encodeTag').value = tagged ? tag : '';
      $('output').value = suggested = tagged ? file.Output.slice(0,-suffix.length) + extension : file.Output;
      update();
    }
    inspect(file?.Options);
  }
};
}
