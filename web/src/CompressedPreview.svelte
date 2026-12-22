<script lang="ts">
  let {path,side,revision}:{path:string;side:'local'|'remote';revision?:string}=$props()
  let percent=$state(10)
  let sample=$state(0)
  let attempt=$state(0)
  let open=$state(false)
  let status=$state('')
  let start=0, end=0
  const url=$derived('/media/play?'+new URLSearchParams({path,side,...(revision?{revision}:{})}))

  function preview() {
    sample=percent
    start=end=0
    status='Loading 12-second preview…'
    attempt++
    open=true
  }

  function load(video:HTMLVideoElement) {
    if(!Number.isFinite(video.duration) || video.duration<=0) {
      status='This browser could not determine the length of the video.'
      return
    }
    start=Math.min(video.duration*sample/100,Math.max(0,video.duration-12))
    end=Math.min(start+12,video.duration)
    video.currentTime=start
    status=''
    video.play().catch(err=>{if(err.name==='NotAllowedError') status='Press play to start.'})
  }

  function stopAtEnd(video:HTMLVideoElement) {
    if(end && !video.paused && video.currentTime>=end) {
      video.pause()
      video.currentTime=end
    }
  }

  function keepInSample(video:HTMLVideoElement) {
    if(end && (video.currentTime<start || video.currentTime>end)) video.currentTime=start
  }

  function release(video:HTMLVideoElement) {
    return ()=>{
      video.pause()
      video.removeAttribute('src')
      video.load()
    }
  }
</script>

<div class="preview">
  <div class="controls">
    <select aria-label="Preview position" bind:value={percent}>
      <option value={0}>Start</option>
      {#each [10,25,50,75,90] as position}<option value={position}>{position}%</option>{/each}
    </select>
    <button type="button" onclick={preview}>Play 12s</button>
    {#if open}<button type="button" class="link" onclick={()=>open=false}>Close preview</button>{/if}
  </div>
  {#if open}
    {#key attempt}
      <!-- svelte-ignore a11y_media_has_caption (Playback uses the video file's existing tracks.) -->
      <video {@attach release} src={url} controls playsinline preload="metadata" aria-label="Compressed video preview"
        onloadedmetadata={event=>load(event.currentTarget)}
        ontimeupdate={event=>stopAtEnd(event.currentTarget)}
        onseeking={event=>keepInSample(event.currentTarget)}
        onplay={event=>{
          const video=event.currentTarget
          if(end && video.currentTime>=end-0.05)video.currentTime=start
        }}
        onerror={()=>status='Could not play this file directly. This browser may not support its format or codecs.'}></video>
    {/key}
    {#if status}<small role="status">{status}</small>{/if}
  {/if}
</div>

<style>
  .preview {display:grid;gap:8px;margin:8px 0 12px}
  .controls {display:flex;gap:8px;align-items:center;flex-wrap:wrap}
  video {display:block;width:100%;max-height:45dvh;background:black;border-radius:8px}
</style>
