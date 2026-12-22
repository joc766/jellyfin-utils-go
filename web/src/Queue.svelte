<script lang="ts">
  import { ArrowDown, ArrowUp, ChevronDown, GripVertical, X, ListOrdered, Pause, Play } from '@lucide/svelte'
  import { bytes, describe, request, folderTransferGroups, type Job } from './media'
  import TransferProgress from './TransferProgress.svelte'
  import Running from './Running.svelte'
  import Activity from './Activity.svelte'
  import JobTitle from './JobTitle.svelte'
  import JobArtwork from './JobArtwork.svelte'
  let { active, waiting, held, history, refresh }: {
    active?: Job; waiting: Job[]; held: Job[]; history: Job[]; refresh: () => Promise<void>
  } = $props()
  let confirmDialog: HTMLDialogElement
  let target = $state<Job>()
  let moving = $state<number>()
  let over = $state<number>()
  let busy = $state(false)
  let message = $state('')
  let beforeDrag: number[] = []
  const entries = $derived(waiting.map(job => ({job, item:describe(job)})))
  const batches=$derived(folderTransferGroups([...(active?[active]:[]),...waiting,...held,...history]))
  const pause = (job:Job) => change(() => request(`/tasks/${job.ID}/pause`, 'POST'))

  function ask(job: Job) {
    target = job
    confirmDialog.showModal()
  }
  async function change(action: () => Promise<unknown>) {
    if (busy) return
    busy = true
    message = ''
    try { await action() }
    catch (e) { message = (e as Error).message }
    finally { await refresh(); busy = false }
  }
  function reorder(before: number[], from: number, to: number) {
    if (from === to || !before.includes(from) || !before.includes(to)) return
    const after = before.filter(id => id !== from)
    after.splice(before.indexOf(to), 0, from)
    change(() => request('/queue/order','PUT',{before,after}))
  }
  function drag(node: HTMLElement, id: number) {
    node.draggable = true
    node.ondragstart = e => {
      if (busy) return e.preventDefault()
      beforeDrag = waiting.map(j => j.ID)
      moving = id
      e.dataTransfer?.setData('text/plain', String(id))
    }
    node.ondragover = e => {
      if (moving == null) return
      e.preventDefault()
      over = id
    }
    node.ondragend = () => { moving = over = undefined }
    node.ondrop = e => {
      if (moving == null) return
      e.preventDefault()
      reorder(beforeDrag, moving, id)
      moving = over = undefined
    }
  }
</script>

{#if batches.length}
  <section class="card">
    <h2>Folder uploads</h2>
    {#each batches as batch (batch.id)}
      <TransferProgress jobs={batch.files} name={batch.name} showFiles/>
    {/each}
  </section>
{/if}
{#if active}
  <section class="card"><div class="eyebrow live">Now running</div><Running job={active} cancel={ask} {pause}/></section>
{/if}
<section class="card">
  <div class="line"><h2>Waiting <span class="count">{waiting.length}</span></h2><small>One job at a time</small></div>
  {#if waiting.length > 1}<p>Drag jobs or use the arrows to change the order.</p>{/if}
  {#each entries as {job,item}, i (job.ID)}
    <div class={['waiting', {moving:moving===job.ID, over:over===job.ID}]} {@attach node => drag(node,job.ID)}>
      <GripVertical size={18}/>
      {#if item.transfer}<JobArtwork {job}/>{/if}
      <div class="grow"><strong><JobTitle {job}/></strong><small>{item.action} · #{job.ID}</small></div>
      <div class="rowButtons">
        {#each [-1,1] as d}
          <button class="icon" disabled={busy || !waiting[i+d]} aria-label={`Move job ${job.ID} ${d<0?'up':'down'}`}
            onclick={() => reorder(waiting.map(j=>j.ID), job.ID, waiting[i+d].ID)}>
            {#if d<0}<ArrowUp size={17}/>{:else}<ArrowDown size={17}/>{/if}
          </button>
        {/each}
        {#if job.CanPause}
          <button class="icon" disabled={busy} aria-label={`Pause job ${job.ID}`} onclick={() => pause(job)}><Pause size={17}/></button>
        {/if}
        <button class="icon danger" disabled={busy} aria-label={`Cancel job ${job.ID}`} onclick={() => ask(job)}><X size={17}/></button>
      </div>
    </div>
  {:else}
    <div class="empty"><ListOrdered/>{active || held.length ? 'No other jobs waiting' : 'Your queue is empty'}</div>
  {/each}
</section>
{#if held.length}
  <section class="card">
    <h2>Paused and stopping <span class="count">{held.length}</span></h2>
    {#each held as job (job.ID)}
      <div class="waiting wrap">
        <JobArtwork {job}/>
        <div class="grow">
          <strong><JobTitle {job}/></strong><small>{describe(job).action} · #{job.ID}</small>
          <small>{job.CleaningUp ? 'Discarding partial transfer…' : job.TotalSize ? `Paused · ${bytes(job.TotalSize)} last reported` : 'Paused'}</small>
          {#if job.ErrMsg}<p class="error">{job.ErrMsg}</p>{/if}
        </div>
        {#if !job.CleaningUp}
          <div class="rowButtons wrap">
            <button disabled={busy} onclick={() => change(() => request(`/tasks/${job.ID}/resume`, 'POST'))}><Play size={17}/>Resume</button>
            <button class="icon danger" disabled={busy} aria-label={`Cancel job ${job.ID}`} onclick={() => ask(job)}><X size={17}/></button>
          </div>
        {/if}
      </div>
    {/each}
  </section>
{/if}
{#if message}<p class="error" role="alert">{message}</p>{/if}
<details class="card history">
  <summary class="line"><h2>Job history <span class="count">{history.length}</span></h2><ChevronDown size={18}/></summary>
  {#if history.length}<Activity jobs={history}/>{:else}<p>No finished jobs yet.</p>{/if}
</details>
<dialog bind:this={confirmDialog} aria-labelledby="cancelHeading">
  {#if target}
    <h2 id="cancelHeading">Cancel job #{target.ID}?</h2>
    <p>{target.Label}</p>
    <p>{target.Media?.Kind==='vmaf'?'This stops the comparison. Any previous scores will be kept.':target.CanPause
      ? 'Cancel discards the partial transfer. Transferring this file again starts from zero.'
      : 'This stops the job even if it has already started. A running guided rip discards its partial MKV.'}</p>
    <div class="line">
      <button onclick={() => confirmDialog.close()}>Keep job</button>
      <button class="danger" onclick={() => {
        const id = target?.ID
        confirmDialog.close()
        change(() => request(`/tasks/${id}`, 'DELETE'))
      }}>Cancel job</button>
    </div>
  {/if}
</dialog>
