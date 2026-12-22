<script lang="ts">
  import { Pencil } from '@lucide/svelte'
  import { request } from './media'
  import { basename, type FileEntry } from './title-files'

  let { path, file, disabled, onSaved }:{
    path:string;file:FileEntry;disabled:boolean;onSaved:()=>void
  }=$props()
  const original=$derived(file.Tag?.Version ?? '')
  const suggestion=$derived(file.Tag?.Height?`${file.Tag.Height}p`:'')
  let tag=$state('')
  let saving=$state(false)
  let error=$state('')
  const extension=$derived(file.Name.slice(file.Name.lastIndexOf('.')))
  const stem=$derived(basename(file.Name).slice(0,-extension.length))
  const suffix=$derived(original?' - '+original:'')
  const base=$derived(suffix && stem.endsWith(suffix)?stem.slice(0,-suffix.length):stem)
  const preview=$derived(`${base}${tag.trim()?' - '+tag.trim():''}${extension}`)

  async function save(event:SubmitEvent) {
    event.preventDefault()
    if(disabled || saving || tag.trim()===original) return
    saving=true
    error=''
    try {
      await request('/library/version-tag','POST',{path,revision:file.Revision,tag:tag.trim()})
      onSaved()
    } catch(e) {error=(e as Error).message}
    finally {saving=false}
  }
</script>

<details ontoggle={event=>{if(event.currentTarget.open){tag=original || suggestion;error=''}}}>
  <summary><Pencil size={16}/>Edit version tag</summary>
  <form onsubmit={save}>
    <label>Version tag<input bind:value={tag} maxlength="100" placeholder={suggestion || 'e.g. 10 Mbps Grain'} disabled={saving}/></label>
    <small>Filename: {preview}</small>
    <small>Leave blank to remove the tag. The Jellyfin copy keeps its current name.</small>
    {#if error}<p class="error" role="alert">{error}</p>{/if}
    <button type="submit" disabled={disabled || saving || tag.trim()===original}>{saving?'Saving…':'Save tag'}</button>
  </form>
</details>

<style>
  summary {cursor:pointer;display:flex;align-items:center;gap:8px;min-height:44px}
  form {display:grid;gap:8px;overflow-wrap:anywhere}
  button {justify-self:start}
</style>
