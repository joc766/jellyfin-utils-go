<script lang="ts">
  import { request } from './media'
  import { versionPath, type FileVersion, type TitleFile } from './title-files'

  let { row, candidates, disabled, onSaved }:{
    row:TitleFile;candidates:FileVersion[];disabled:boolean;onSaved:()=>void
  }=$props()
  const raw=$derived(row.rawSource)
  const choice=$derived(row.choice===undefined?'automatic':row.choice || 'none')
  let selection=$state<string>()
  let saving=$state(false)
  let error=$state('')
  const value=$derived(selection ?? choice)

  async function save(event:SubmitEvent) {
    event.preventDefault()
    const output=row.compressed
    if(!output?.local || disabled || saving || value===choice) return
    const raw=candidates.find(file=>versionPath(file)===value)
    saving=true
    error=''
    try {
      await request('/library/raw-source','PUT',{
        output:versionPath(output),outputRevision:output.local.Revision,
        raw:value==='automatic'?null:value==='none'?'':value,rawRevision:raw?.local?.Revision
      })
      onSaved()
    } catch(e) {error=(e as Error).message}
    finally {saving=false}
  }
</script>

<details>
  <summary>Raw source · {row.source==='assumed'?'Assumed':row.source==='selected'?(row.choice?'Selected':'None'):'Not linked'}</summary>
  {#if raw}<small>{raw.name}</small>
  {:else if row.choice}<small>The selected raw source is not available.</small>{/if}
  <form onsubmit={save}>
    <label>Raw source
      <select aria-label="Raw source" value={value} onchange={event=>selection=event.currentTarget.value} disabled={saving}>
        <option value="automatic">Automatic</option>
        <option value="none">No raw source</option>
        {#if row.choice && !candidates.some(file=>versionPath(file)===row.choice)}
          <option value={row.choice} disabled>Selected source is unavailable</option>
        {/if}
        {#each candidates as candidate (versionPath(candidate))}
          <option value={versionPath(candidate)}>{candidate.name}</option>
        {/each}
      </select>
    </label>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <button disabled={disabled || saving || value===choice}>{saving?'Saving…':'Save source'}</button>
  </form>
</details>

<style>
  summary {cursor:pointer;min-height:44px;display:flex;align-items:center}
  form {display:grid;gap:8px;margin-top:8px;overflow-wrap:anywhere}
  select {width:100%}
  button {justify-self:start}
</style>
