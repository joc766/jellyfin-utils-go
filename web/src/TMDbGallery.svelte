<script lang="ts">
  import { Image, X } from '@lucide/svelte'
  import { request } from './media'

  let { imdb, kind, art, selected, disabled=false, saving=$bindable(''), committed }:{
    imdb:string;kind:string;art:'poster'|'thumb';selected:string;disabled?:boolean;saving?:string
    committed:(art:'poster'|'thumb',path:string)=>void
  }=$props()
  type Artwork = { file_path:string; Width:number; Height:number; iso_639_1:string }
  let images=$state.raw<Artwork[]>()
  let open=$state(false)
  let loading=$state(false)
  let error=$state('')
  let visible=$state(18)
  const query=$derived(new URLSearchParams({imdb,kind,art}).toString())
  const galleryURL=$derived('/tmdb/gallery?'+query)
  const thumb=(path:string)=>'/tmdb/thumbnail?'+new URLSearchParams({art,path})
  const heading=$derived(art==='poster'?'Poster':'Thumb')

  async function browse() {
    open=true
    if (images || loading) return
    loading=true
    error=''
    try {images=await request<Artwork[]>(galleryURL)}
    catch(e){error=(e as Error).message}
    finally {loading=false}
  }

  async function choose(path:string) {
    if (saving || disabled) return
    saving=path
    error=''
    try {
      await request(galleryURL,'POST',{path})
      committed(art,path)
      open=false
    } catch(e) {error=(e as Error).message}
    finally {saving=''}
  }
</script>

<section aria-label="TMDb gallery">
  <div class="line wrap">
    {#if !open}
      <button class="link" disabled={disabled} onclick={browse}><Image size={17}/>Browse TMDb {art}s</button>
    {:else}
      <button class="icon" aria-label={`Close ${art} gallery`} disabled={!!saving} onclick={()=>open=false}><X size={19}/></button>
    {/if}
  </div>
  {#if open}
    {#if loading}<p role="status">Loading {art}s…</p>{/if}
    {#if error}
      <p class="error" role="alert">{error}</p>
      {#if !images}<a href="#settings">Open Settings</a> <button class="link" onclick={browse}>Retry</button>{/if}
    {/if}
    {#if images?.length}
      <div class={['gallery',{portraits:art==='poster'}]}>
        {#each images.slice(0,visible) as image,i (image.file_path)}
          <button class="choice" disabled={!!saving || disabled} aria-label={`Use ${art} ${i+1}`} aria-pressed={image.file_path===selected}
            onclick={()=>choose(image.file_path)}>
            <img src={thumb(image.file_path)} loading="lazy" alt={`${heading} ${i+1}`}/>
            <small>{image.Width} × {image.Height} px{saving===image.file_path?' · Saving…':image.file_path===selected?' · Selected':''}</small>
          </button>
        {/each}
      </div>
      {#if images.length>visible}<button class="link" onclick={()=>visible+=18}>Show more {art}s</button>{/if}
    {:else if images}
      <p>TMDb has no {art}s for this title.</p>
    {/if}
    <small>This product uses the TMDB API but is not endorsed or certified by TMDB.</small>
  {/if}
</section>

<style>
  .gallery {display:grid;grid-template-columns:repeat(auto-fill,minmax(min(145px,100%),1fr));gap:10px;margin:12px 0}
  .choice {display:grid;justify-items:stretch;padding:5px;gap:4px}
  .choice img {display:block;aspect-ratio:16/9;width:100%;object-fit:cover;border-radius:6px}
  .gallery.portraits img {aspect-ratio:2/3}
  .choice[aria-pressed=true] {border-color:var(--mint)}
</style>
