<script lang="ts">
  import { Check, CircleAlert, Ban, ChevronDown } from '@lucide/svelte'
  import { describe, clockTime, type Job } from './media'
  import JobTitle from './JobTitle.svelte'
  import JobArtwork from './JobArtwork.svelte'
  let { jobs }: { jobs: Job[] } = $props()
  const entries = $derived(jobs.map(job => ({job, item:describe(job), m:job.MakeMKV})))
</script>

{#each entries as {job,item,m} (job.ID)}
  <details class="activity">
    <summary>
      <span class={'state ' + job.Status}>
        {#if job.Status === 'completed'}<Check size={16}/>{:else if job.Status === 'failed'}<CircleAlert size={16}/>{:else}<Ban size={16}/>{/if}
      </span>
      {#if item.transfer}<JobArtwork {job}/>{/if}
      <span class="grow"><strong><JobTitle {job}/></strong><small>{item.action} · #{job.ID}</small></span>
      <span class="right"><span class={job.Status}>{job.Status}</span><small>{clockTime(job.ElapsedSeconds)}</small></span>
      <ChevronDown size={16}/>
    </summary>
    <div class="info">
      {job.Label}
      {#if item.transfer}<p>{job.Media?.Output}</p>{/if}
      {#if job.EndedAt}<p>{new Date(job.EndedAt).toLocaleString()}</p>{/if}
      {#if job.Media?.Options}<details><summary>Encode settings</summary><pre>{JSON.stringify(job.Media.Options,null,2)}</pre></details>{/if}
      {#if job.ErrMsg}<pre class="error">{job.ErrMsg}</pre>{/if}
      {#if m}
        <p>{m.Disc} {m.DiscType}</p>
        {#each Object.entries(m.Drives || {}) as [id,name]}<p>Drive {id} · {name}</p>{/each}
        {#each Object.entries(m.Titles || {}) as [id,title]}<p>Title {id} · {title.Duration} · {title.Name}</p>{/each}
      {/if}
    </div>
  </details>
{/each}
