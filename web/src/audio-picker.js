export function setupAudioPicker($) {
  const player=$('samplePlayer');
  const output=$('audioOutput');
  const languageNames=new Intl.DisplayNames(['en'],{type:'language',fallback:'none'});
  let tracks=[], selected=new Set(), primary, source, sampleTrack;
  const multiple=()=>output.value==='selected';

  function stop() {
    sampleTrack=undefined;
    player.pause();
    player.removeAttribute('src');
    player.load();
    $('audioSample').hidden=true;
  }

  function sample(track) {
    sampleTrack=track;
    const position=$('audioPosition');
    const percent=parseInt(position.value,10);
    const query=new URLSearchParams({...source,track,percent});
    $('audioSample').hidden=false;
    $('sampleStatus').textContent=`Preparing track ${track+1} · ${position.selectedOptions[0].textContent}…`;
    player.src='/audio/preview?'+query;
    player.play().catch(err=>{
      if (err.name==='NotAllowedError' && sampleTrack===track) {
        $('sampleStatus').textContent=`Track ${track+1} · press play to listen`;
      }
    });
  }
  player.onloadeddata=()=>{
    if (sampleTrack!==undefined) $('sampleStatus').textContent=`Track ${sampleTrack+1} · 12-second sample`;
  };
  player.onerror=()=>{
    if (sampleTrack!==undefined) $('sampleStatus').textContent=`Couldn’t play track ${sampleTrack+1}. Try another position or inspect the file again.`;
  };
  $('audioPosition').onchange=()=>{
    if (sampleTrack!==undefined) sample(sampleTrack);
  };
  $('stopSample').onclick=stop;

  function summary() {
    if (!source) return;
    const muted=output.value==='none';
    const track=tracks[primary];
    const kept=multiple()?tracks.filter(t=>selected.has(t.index)):track?[track]:[];
    const hidden=kept.filter(t=>$('hideForeignAudio').checked && t.foreign).length;
    let message;
    if (!tracks.length || muted) message=tracks.length?'The output will have no audio.':'No audio tracks found.';
    else if (multiple()) message=kept.length?`Keeping ${kept.length} ${kept.length===1?'track':'tracks'} as AAC with the original channel count.`:'Select the tracks to keep.';
    else if (!track) message='Choose one source track.';
    else if (output.value==='copy') message=`Track ${track.index+1} → stereo AAC first, original ${track.codec} · ${track.channels || '?'} ch second. The original is copied without re-encoding if MP4 supports it.`;
    else if (output.value==='surround') message=track.channels>=6?`Track ${track.index+1} → stereo AAC first, 5.1 AAC second.`:'Choose a source with at least 6 channels for 5.1 AAC.';
    else message=`Track ${track.index+1} → stereo AAC.`;
    if (!muted && hidden) message+=` ${hidden} selected ${hidden===1?'track is':'tracks are'} hidden by the filter.`;
    $('audioSummary').textContent=message;
  }
  function draw() {
    const filtered=$('hideForeignAudio').checked;
    const visible=tracks.filter(t=>!filtered || !t.foreign);
    const multi=multiple();
    if (filtered && tracks[sampleTrack]?.foreign) stop();
    $('audioTracks').replaceChildren(...visible.map(({index,language,codec,channels,title})=>{
      const row=document.createElement('div');
      row.className='audio-track';
      const label=document.createElement('label');
      const keep=document.createElement('input');
      keep.type=multi?'checkbox':'radio';
      if (!multi) keep.name='sourceAudioTrack';
      keep.disabled=output.value==='none';
      keep.checked=multi?selected.has(index):index===primary;
      keep.setAttribute('aria-label',`${multi?'Keep':'Use'} track ${index+1}`);
      keep.oninput=()=>{
        if (!multi) primary=index;
        else if (keep.checked) selected.add(index);
        else selected.delete(index);
        summary();
      };
      const details=document.createElement('span');
      details.textContent=`Track ${index+1} · ${language} · ${codec} · ${channels || '?'} ch`;
      if (title) {
        const text=document.createElement('small');
        text.textContent=title;
        details.append(text);
      }
      label.append(keep,details);
      const play=document.createElement('button');
      play.type='button';
      play.textContent='Listen';
      play.setAttribute('aria-label',`Listen to track ${index+1}`);
      play.onclick=()=>sample(index);
      row.append(label,play);
      return row;
    }));
    if (!visible.length && tracks.length) $('audioTracks').textContent='No English or untagged tracks. Turn off the filter to see all tracks.';
    summary();
  }
  $('hideForeignAudio').oninput=draw;
  output.oninput=()=>{
    if (!multiple() && output.value!=='none' && primary===undefined && selected.size===1) {
      [primary]=selected;
    }
    draw();
  };

  function inspect(input, media, options) {
    const same=source?.input===input && source?.revision===media.Revision;
    if (!same) stop();
    source={input,revision:media.Revision};
    tracks=(media.Audio ?? []).map((track,index)=>{
      const tag=track.Tags?.Language?.trim() ?? '';
      const english=/^(eng|en|english)(?:[-_].+)?$/i.test(tag);
      const unknown=!tag || /^(und|unk|unknown|mul|mis)$/i.test(tag);
      const lang=/^[a-z]{2,3}$/i.test(tag)?languageNames.of(tag):undefined;
      return {index, english, foreign:!english && !unknown, language:english?'English':unknown?'Unknown language':lang || tag,
        codec:track.codec_name || 'Unknown codec', channels:track.Channels, title:track.Tags?.Title};
    });
    if (!same || options) {
      $('hideForeignAudio').checked=tracks.some(t=>t.english);
      const mode=options && (options.Audio || (tracks[options.Track]?.channels>=6?'surround':'stereo'));
      output.value=mode || 'selected';
      const previous=mode==='selected'?(options.Tracks || []):[];
      selected=new Set(previous.filter(index=>tracks[index]));
      primary=tracks[options?.Track]?.index;
      if (!options && tracks.length===1) {
        selected.add(0);
        primary=0;
      }
    }
    $('audioChoices').hidden=!tracks.length;
    draw();
  }
  function reset() {
    stop();
    source=undefined;
    tracks=[];
    selected.clear();
    primary=undefined;
    $('audioChoices').hidden=true;
    $('audioTracks').replaceChildren();
    $('audioSummary').textContent='Inspect the source to choose audio tracks.';
  }
  return {
    inspect,reset,stop,
    ready:()=>!!source && (!tracks.length || output.value==='none' ||
      (multiple()?selected.size>0:primary!==undefined && (output.value!=='surround' || tracks[primary].channels>=6))),
    options:()=>({audio:!tracks.length?'none':output.value,
      tracks:multiple()?[...selected].sort((a,b)=>a-b):undefined,
      track:multiple()?undefined:primary,inputRevision:source?.revision})
  };
}
