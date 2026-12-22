<script lang="ts">
  import { Trash2 } from '@lucide/svelte'
  import { request } from './media'

  let { side, path, revision, otherCopy, onRemoved, buttonText }:{
    side:string;path:string;revision?:string;otherCopy?:boolean;onRemoved:(name:string)=>void;buttonText?:string
  }=$props()
  let dialog:HTMLDialogElement
  let busy=$state(false)
  let error=$state('')
  const name=$derived(path.split('/').at(-1) || path)

  async function remove() {
    if (busy || !revision) return
    busy=true
    error=''
    try {
      await request('/library/file','DELETE',{side,path,revision,permanent:true})
      dialog.close()
      onRemoved(name)
    } catch(e) {
      error=(e as Error).message
    } finally {
      busy=false
    }
  }
</script>

<button class={buttonText?'link danger':'icon danger'}
  aria-label={buttonText?`${buttonText}: ${name}`:`Delete ${name}`} disabled={!revision}
  onclick={()=>{error='';dialog.showModal()}}><Trash2 size={17}/>{#if buttonText}{buttonText}{/if}</button>
<dialog bind:this={dialog} aria-label="Delete file">
  <h2>Permanently delete {side==='remote'?'remote':'local'} file?</h2>
  <p>{path}</p>
  <p>This cannot be undone. Any copy on the other machine will stay in place.</p>
  {#if otherCopy===false}<p>There is no verified copy on the other machine.</p>{/if}
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  <div class="rowButtons wrap">
    <button disabled={busy} onclick={()=>dialog.close()}>Keep file</button>
    <button class="danger" disabled={busy} onclick={remove}>{busy?'Deleting…':'Delete permanently'}</button>
  </div>
</dialog>
