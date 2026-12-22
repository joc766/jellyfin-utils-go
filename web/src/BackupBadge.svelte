<script lang="ts">
  import { ShieldCheck } from '@lucide/svelte'
  import { request } from './media'

  type BackupStatus = {Status:string;CheckedAt?:number}
  let { kind, folder, remoteRaw='', remoteCompressed='', jobRevision, busy=false }:{
    kind:string;folder:string;remoteRaw?:string;remoteCompressed?:string;jobRevision:string;busy:boolean
  }=$props()
  let visible=$state(false)
  let backup=$state<BackupStatus>()

  function observe(node:HTMLElement) {
    const observer=new IntersectionObserver(entries=>{
      visible=entries.some(entry=>entry.isIntersecting)
    })
    observer.observe(node)
    return ()=>observer.disconnect()
  }

  $effect(()=>{
    jobRevision
    backup=undefined
    if(!visible || busy) return
    const input={kind,folder,remoteRaw,remoteCompressed}
    const controller=new AbortController()
    let timer:number
    async function check() {
      let delay=20000
      try {
        const signal=AbortSignal.any([controller.signal,AbortSignal.timeout(15000)])
        const result=await request<BackupStatus>('/library/backup','POST',input,signal)
        if(!controller.signal.aborted) backup=result
        if(result.Status==='checking') delay=5000
      } catch {
        if(!controller.signal.aborted) backup=undefined
      }
      if(!controller.signal.aborted) timer=window.setTimeout(check,delay)
    }
    void check()
    return ()=>{controller.abort();clearTimeout(timer)}
  })
</script>

<span class="backup-slot" {@attach observe}>
  {#if backup?.Status==='verified'}
    <span class="verified" role="img" aria-label="Verified remote backup"
      title={'All local files match the remote backup'+(backup.CheckedAt?' · '+new Date(backup.CheckedAt).toLocaleString():'')}>
      <ShieldCheck size={16}/><span>Backup verified</span>
    </span>
  {:else if backup?.Status==='checking'}
    <small>Verifying backup…</small>
  {/if}
</span>

<style>
  .backup-slot {display:block;min-height:1px}
  .verified {display:inline-flex;align-items:center;gap:4px;color:var(--mint);margin-top:4px;font-size:12px}
  .verified :global(svg) {flex-shrink:0}
</style>
