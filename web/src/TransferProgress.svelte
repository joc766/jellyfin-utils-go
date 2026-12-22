<script lang="ts">
  import { Pause, Play, Square, ChevronDown, Clock } from '@lucide/svelte'
  import { request, titleJobStatus, type Job } from './media'
  import TransferProgress from './TransferProgress.svelte'

  let {jobs,name,showFiles=false}:{jobs:Job[];name:string;showFiles?:boolean}=$props()
  let busy=$state(false)
  let error=$state('')
  const pending=$derived(jobs.filter(job=>!job.Finished))
  const percent=$derived(jobs.length?jobs.reduce((sum,job)=>sum+
    (job.Status==='completed'?100:Math.max(0,Math.min(100,job.Percent || 0))),0)/jobs.length:0)
  const current=$derived(pending.find(job=>job.Status==='running') ?? pending[0])
  const status=$derived(showFiles?`${jobs.filter(job=>job.Status==='completed').length}/${jobs.length} complete`:
    current?.Status==='pausing'?'Pausing':current?.Status==='cancelling'?'Cancelling':
    current?titleJobStatus(current).split(' · ')[0]:'')
  const waiting=$derived(pending.every(job=>job.Status==='queued'))
  const paused=$derived(pending.every(job=>job.Status==='paused'))

  async function change(action:'pause'|'resume'|'cancel') {
    if(busy) return
    if(action==='cancel' && !confirm(`Cancel ${name}? Unfinished output will be discarded.`)) return
    const affected=pending.filter(job=>action==='pause'?(job.CanPause && (job.Status==='queued' || job.Status==='running')):
      action==='resume'?(job.Status==='paused' && !job.CleaningUp):!job.CleaningUp && job.Status!=='cancelling')
    // Hold or cancel waiting jobs before acting on the running file so the
    // serial worker does not start another file from this folder.
    affected.sort((a,b)=>Number(b.Status==='queued')-Number(a.Status==='queued'))
    busy=true
    error=''
    const failures:string[]=[]
    try {
      for(const job of affected) {
        try {
          await request(`/tasks/${job.ID}${action==='cancel'?'':'/'+action}`,action==='cancel'?'DELETE':'POST')
        } catch(e) { failures.push(`#${job.ID}: ${(e as Error).message}`) }
      }
      error=failures.join(' · ')
    } finally {busy=false}
  }
</script>

{#if pending.length}
  <details class={['transfer-progress',{batch:showFiles,queued:waiting,paused}]}>
    <summary aria-label={`${current.Media?.Kind==='vmaf'?'VMAF':'Transfer'} controls for ${name}`} title={`${name} · ${status} · ${Math.round(percent)}%`}>
      <span class="ring" role="progressbar" aria-label={status} aria-valuenow={Math.round(percent)}
        style:background={`conic-gradient(currentColor ${percent}%, #394550 0)`}>
        <span>{#if paused}<Play size={14}/>{:else if waiting}<Clock size={15}/>{:else if current.Status==='cancelling'}<Square size={13}/>{:else}<Pause size={14} fill="currentColor"/>{/if}</span>
      </span>
      <span class="caption">
        {#if showFiles}<strong>{name}</strong>{/if}
        {#if showFiles || current.EncodePass || current.Media?.Kind==='vmaf' || current.Status!=='running' || current.TransferPhase==='verifying' || current.TransferPhase==='publishing'}
          <small>{status}</small>
        {/if}
      </span>
      <ChevronDown class="toggle" size={15}/>
    </summary>
    <div class="line wrap">
      {#if pending.some(job=>job.CanPause && (job.Status==='queued' || job.Status==='running'))}
        <button disabled={busy} onclick={()=>change('pause')}><Pause size={15}/>{showFiles?'Pause all':'Pause'}</button>
      {/if}
      {#if pending.some(job=>job.Status==='paused' && !job.CleaningUp)}
        <button disabled={busy} onclick={()=>change('resume')}><Play size={15}/>{showFiles?'Resume paused files':'Resume'}</button>
      {/if}
      {#if pending.some(job=>!job.CleaningUp && job.Status!=='cancelling')}
        <button class="danger" disabled={busy} onclick={()=>change('cancel')}><Square size={15}/>{showFiles?'Cancel all':'Cancel'}</button>
      {/if}
    </div>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    {#if showFiles}
      {#each jobs as job (job.ID)}
        <div class="child">
          <div>{job.Media?.Input || job.Label}</div>
          {#if job.Finished}<small>{job.Status}</small>
          {:else}<TransferProgress jobs={[job]} name={job.Media?.Input || job.Label}/>{/if}
        </div>
      {/each}
    {/if}
  </details>
{/if}

<style>
  details {color:var(--mint);min-width:0}
  .queued {color:var(--sub)}
  .paused {color:#ffcf90}
  .batch {padding:8px 12px;background:var(--bg);border-radius:12px;margin:10px 0}
  summary {display:flex;gap:6px;align-items:center;cursor:pointer;list-style:none;overflow-wrap:anywhere;min-height:44px;width:fit-content}
  summary::-webkit-details-marker {display:none}
  .batch > summary {width:100%;gap:12px}
  .caption:empty {display:none}
  .batch > summary .caption {flex:1;color:white;font-size:14px}
  details[open] > summary :global(.toggle) {transform:rotate(180deg)}
  .ring {width:32px;height:32px;display:grid;place-items:center;border-radius:50%;flex:none}
  .ring > span {width:25px;height:25px;display:grid;place-items:center;border-radius:50%;background:var(--surface)}
  .line {justify-content:flex-start;gap:6px}
  button {padding:8px 10px;color:white;font-size:13px}
  .child {border-top:1px solid var(--border);padding:8px;overflow-wrap:anywhere;color:white;font-size:14px}
  details > .line {margin-block:8px}
</style>
