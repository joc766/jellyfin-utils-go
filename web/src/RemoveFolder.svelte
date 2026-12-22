<script lang="ts">
  import { Search, ShieldCheck, Trash2 } from '@lucide/svelte'
  import { request } from './media'

  type Verification = {Status:string; Fingerprint?:string; Files?:number; IgnoredFiles?:number; Problem?:string; Folders?:string[]}
  let { kind, folder, remoteRaw, remoteCompressed, onRemoved, onConflict, disabled }:{
    kind:string;folder:string;remoteRaw?:string;remoteCompressed?:string
    onRemoved:()=>void;onConflict:()=>void;disabled:boolean
  }=$props()
  let dialog:HTMLDialogElement
  let result=$state<Verification>()
  let check=$state(0)
  let checking=$state(false)
  let deleting=$state(false)
  let error=$state('')
  let acknowledged=$state(false)
  const input=$derived({kind,folder,remoteRaw,remoteCompressed,wholeTitle:true})
  const withoutBackup=$derived(result?.Status==='local-only')
  const checkedFolders=$derived(result?.Folders ?? [])
  const explanation=$derived(result?.Status==='different'?(result.Problem || 'Some local files or folders do not have matching copies on Jellyfin.'):
    result?.Status==='unavailable'?(result.Problem || 'Could not verify this folder. Check that Jellyfin and the local drive are reachable.'):'')

  $effect(()=>{
    const target=input
    if(!check) return
    const controller=new AbortController()
    let timer:number
    result=undefined
    checking=true
    async function verify() {
      try {
        const status=await request<Verification>('/library/backup','POST',target,controller.signal)
        if(controller.signal.aborted) return
        result=status
        if(status.Status==='checking') {
          timer=window.setTimeout(verify,4000)
          return
        }
      } catch {
        if(controller.signal.aborted) return
        result={Status:'unavailable'}
      }
      checking=false
    }
    void verify()
    return ()=>{controller.abort();clearTimeout(timer)}
  })

  async function remove() {
    if(!result?.Fingerprint || deleting || disabled || (withoutBackup && !acknowledged)) return
    deleting=true
    error=''
    try {
      await request('/library/remove-folder','POST',{...input,fingerprint:result.Fingerprint,permanent:true,
        ...(withoutBackup?{withoutBackup:true}:{})})
      dialog.close()
      onRemoved()
    } catch(e) {
      error=(e as Error).message
      result=undefined
    } finally {
      deleting=false
    }
  }

  function verifyBackup() {
    error=''
    check++
  }
</script>

<div class="cleanup">
  <div>
    {#if withoutBackup}
      <small class="warning">No matching title on Jellyfin. Cleanup removes all local versions.</small>
    {:else if result?.Fingerprint}
      <small class="verified"><ShieldCheck size={15}/>{result.Files?`${result.Files} ${result.Files===1?'file':'files'} verified on Jellyfin`:'No files requiring backup'}</small>
    {:else}
      <small role="status">{checking?'Checking Jellyfin…':explanation || 'Check the entire local title, including Raw and Compressed folders. Ignored files do not require a backup.'}</small>
    {/if}
  </div>
  {#if result?.Fingerprint}
    <button class="danger" disabled={disabled} onclick={()=>{error='';acknowledged=false;dialog.showModal()}}>
      <Trash2 size={16}/>{withoutBackup?'Delete unbacked title':'Delete local title'}
    </button>
  {:else}
    <button disabled={disabled || checking} onclick={verifyBackup}><Search size={16}/>{checking?'Checking…':'Check Jellyfin'}</button>
  {/if}
</div>

<dialog bind:this={dialog} aria-label="Delete local title" oncancel={e=>{if(deleting)e.preventDefault()}}
  onclose={()=>{if(error)onConflict()}}>
  <h2>Delete the entire local title?</h2>
  <p><strong>{folder}</strong></p>
  {#if result?.Fingerprint}
    <p>This permanently deletes these local folders and everything in them:</p>
    <ul>{#each checkedFolders as path (path)}<li>{path}</li>{/each}</ul>
  {/if}
  {#if withoutBackup}
    <label class="acknowledge"><input type="checkbox" bind:checked={acknowledged} disabled={deleting}/>I understand this title has no Jellyfin backup.</label>
  {:else if result?.Fingerprint}
    <p>Your Jellyfin copies are kept.</p>
  {/if}
  {#if result?.IgnoredFiles}<p>Local ignored files will be discarded without a backup.</p>{/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  <div class="line wrap">
    <button disabled={deleting} onclick={()=>dialog.close()}>Keep title</button>
    <button class="danger" disabled={deleting || disabled || !result?.Fingerprint || (withoutBackup && !acknowledged)} onclick={remove}>{deleting?'Rechecking and deleting…':'Delete permanently'}</button>
  </div>
</dialog>

<style>
  .cleanup {display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap;gap:10px;padding-top:10px}
  .cleanup > div {flex:1 1 220px}
  small {margin-top:4px}
  .verified {color:var(--mint);display:flex;align-items:center;gap:5px}
  .warning {color:#ffcf90}
  .acknowledge {display:flex;align-items:start;gap:8px;font-size:14px}
</style>
