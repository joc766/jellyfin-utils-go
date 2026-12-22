<script lang="ts">
  import { Disc3, Film, CircleStop, Pause } from '@lucide/svelte'
  import { bytes, describe, clockTime, type Job } from './media'
  import JobTitle from './JobTitle.svelte'
  import JobArtwork from './JobArtwork.svelte'
  let { job, cancel, pause }: { job: Job; cancel?: (job: Job) => void; pause?: (job: Job) => void } = $props()
  const stopping = $derived(job.Status === 'cancelling' || job.Status === 'pausing')
  const publishing = $derived(job.TransferPhase === 'publishing')
  const item = $derived(describe(job))
  const quality = $derived(job.Media?.Kind==='vmaf')
  const m = $derived(job.MakeMKV)
  const phaseLabels: Record<string,string|undefined> = $derived({
    checking:'Checking the destination for a partial transfer…',
    starting:'Starting rsync…',
    resuming:`Preparing to resume with rsync · ${bytes(job.TotalSize)} already staged`,
    verifying:'Verifying the file checksum…',
    publishing:'Publishing the verified file…'
  })
  const phase = $derived(phaseLabels[job.TransferPhase ?? ''])
</script>

<div class="running">
  <div class="line">
    {#if item.transfer}<JobArtwork {job}/>{:else}<div class="tile">{#if item.encode || quality}<Film/>{:else}<Disc3/>{/if}</div>{/if}
    <div class="grow"><h2><JobTitle {job}/></h2><small>{item.action} · #{job.ID}</small></div>
    <b class="percent">{job.Percent.toFixed(1)}%</b>
  </div>
  <progress max="100" value={job.Percent} aria-label="Overall progress"></progress>
  <div class="times">
    <div><small>Elapsed</small>{clockTime(job.ElapsedSeconds)}</div>
    <div><small>{job.EncodePass?'Pass remaining':'Est. remaining'}</small>{job.RemainingSeconds ? clockTime(job.RemainingSeconds) : '—'}</div>
    {#if item.encode || quality}<div><small>Speed</small>{job.Speed ? `${job.Speed}×` : '—'}</div>{/if}
    {#if item.transfer}
      <div><small>Rsync rate</small>
        {#if job.TransferBytesPerSecond}
          {(job.TransferBytesPerSecond / 1e6).toFixed(2)} MB/s
        {:else}—{/if}
      </div>
    {/if}
  </div>
  {#if item.transfer && job.TransferTotalBytes}
    <p>{job.Status==='pausing'?'Pausing and keeping staged data…':job.Status==='cancelling'?'Discarding partial transfer…':phase ?? `${bytes(job.TotalSize)} of ${bytes(job.TransferTotalBytes)}`}</p>
  {/if}
  {#if cancel}
    <div class="info">{job.Label}</div>
    {#if m}
      <p>{m.TotalName}</p>
      {#if m.Max > 0 && m.CurrentName}
        <div class="line"><span>{m.CurrentName}</span><span>{(100*m.Current/m.Max).toFixed(1)}%</span></div>
        <progress value={m.Current} max={m.Max} aria-label="Current phase"></progress>
      {/if}
    {:else if quality && job.Duration}
      <p>Compared {clockTime(job.OutTimeSeconds)} of {clockTime(job.Duration)}</p>
    {:else if job.EncodePass===1}
      <p>Analyzed {clockTime(job.OutTimeSeconds)} of {clockTime(job.Duration)}</p>
    {:else if item.encode}
      <p>Encoded {clockTime(job.OutTimeSeconds)} of {clockTime(job.Duration)} · {bytes(job.TotalSize)}</p>
    {/if}
    <div class="rowButtons wrap">
      {#if job.CanPause && pause}
        <button disabled={stopping || publishing} onclick={() => pause?.(job)}><Pause size={17}/>Pause</button>
      {/if}
      <button class="danger" disabled={stopping || publishing} onclick={() => cancel?.(job)}>
        <CircleStop size={17}/>{job.Status === 'cancelling' ? 'Cancelling…' : 'Cancel job'}
      </button>
    </div>
  {/if}
</div>
