<script lang="ts">
  import { ChevronDown } from '@lucide/svelte'
  import { clockTime, request } from './media'
  import { scoreLabel, type FileEntry, type FileVersion } from './title-files'

  let {output,file,paired,references,disabled,onQueued}:{
    output:string;file:FileEntry;paired?:FileVersion;references:FileVersion[]
    disabled:boolean;onQueued:(id:number)=>void
  }=$props()
  let choice=$state('')
  let full=$state(false)
  let sending=$state(false)
  let error=$state('')
  const raw=$derived(references.find(v=>paired?v===paired:v.name===choice))
  const results=$derived(file.VMAF ?? [])

  async function queue() {
    if(!raw?.local || disabled || sending) return
    sending=true
    error=''
    try {
      const {ID}=await request<{ID:number}>('/vmaf','POST',{
        raw:`${raw.inventory.localRoot}/${raw.name}`,rawRevision:raw.local.Revision,
        output,outputRevision:file.Revision,full
      })
      onQueued(ID)
    } catch(e) {error=(e as Error).message}
    finally {sending=false}
  }
</script>

<details>
  <summary>{results.length?scoreLabel(results[0]):'Video quality · VMAF'}<ChevronDown size={16}/></summary>
  {#each results as test}
    <div class="result">
      <strong>{scoreLabel(test)}</strong>
      <small>{clockTime(test.Start)}–{clockTime(test.Start+test.Duration)} · {test.Frames.toLocaleString()} frames</small>
      <small>{test.Width} × {test.Height} · {test.Model} · {new Date(test.Tested).toLocaleDateString()}</small>
      <small>Compared with {test.Raw.split('/').slice(3).join('/')}</small>
    </div>
  {/each}
  {#if paired && !raw || !references.length}
    <p>Requires a matching local 720p or 1080p progressive Blu-ray reference.</p>
  {:else}
    {#if paired}
      <small>Raw reference: {paired.name}</small>
    {:else}
      <label>Raw reference
        <select bind:value={choice}>
          <option value="">Choose the matching Blu-ray video</option>
          {#each references as item}<option value={item.name}>{item.name}</option>{/each}
        </select>
      </label>
    {/if}
    <div class="segments" role="group" aria-label="VMAF coverage">
      <button aria-pressed={!full} onclick={()=>full=false}>2 min sample</button>
      <button aria-pressed={full} onclick={()=>full=true}>Full title</button>
    </div>
    <small>{full?'Compares every frame. This can take hours.':'Tests 10:00–12:00. Shorter videos use the middle two minutes or the entire clip.'}</small>
    <button class="run" disabled={disabled || !raw || sending} onclick={queue}>Queue VMAF test</button>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
  {/if}
</details>

<style>
  summary {display:flex;align-items:center;justify-content:space-between;min-height:44px;font-size:14px;color:var(--mint)}
  .segments,.run,select {margin:10px 0;width:100%}
  button {flex:1;min-height:44px}
  small {display:block;overflow-wrap:anywhere;line-height:1.5}
  .result {background:var(--bg);padding:10px;border-radius:8px;margin-bottom:10px}
  strong {font-size:14px}
</style>
