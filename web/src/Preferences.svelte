<script lang="ts">
  import { onMount } from 'svelte'
  import { request } from './media'

  type Preferences = {
    localBase: string; activeLocalBase: string; omdbConfigured: boolean; tmdbConfigured: boolean
    jellyfinHost: string; jellyfinUser: string; jellyfinBase: string; ignoredFiles: string
  }
  const fields = ['localBase', 'jellyfinHost', 'jellyfinUser', 'jellyfinBase', 'ignoredFiles'] as const
  let { onSaved }: { onSaved: () => void } = $props()
  let saved = $state.raw<Preferences>()
  let draft = $state({localBase:'', jellyfinHost:'', jellyfinUser:'', jellyfinBase:'', ignoredFiles:''})
  let key = $state('')
  let removeKey = $state(false)
  let tmdbKey = $state('')
  let removeTMDbKey = $state(false)
  let busy = $state(false)
  let notice = $state('')
  let error = $state('')

  function loadDraft(data: Preferences) {
    saved = data
    for (const field of fields) draft[field] = data[field]
  }
  async function load() {
    error = ''
    try { loadDraft(await request<Preferences>('/settings')) }
    catch (e) { error = (e as Error).message }
  }
  onMount(() => { void load() })

  async function run(action: () => Promise<void>) {
    if (busy) return
    busy = true
    error = notice = ''
    try { await action() }
    catch (e) { error = (e as Error).message }
    finally { busy = false }
  }
  function save(event: SubmitEvent) {
    event.preventDefault()
    void run(async () => {
      const changes: Record<string, string> = {}
      for (const field of fields) {
        if (draft[field].trim() !== saved?.[field]) changes[field] = draft[field].trim()
      }
      if (removeKey || key.trim()) changes.omdbKey = removeKey ? '' : key.trim()
      if (removeTMDbKey || tmdbKey.trim()) changes.tmdbKey = removeTMDbKey ? '' : tmdbKey.trim()
      loadDraft(await request<Preferences>('/settings', 'PUT', changes))
      key = ''
      removeKey = false
      tmdbKey = ''
      removeTMDbKey = false
      notice = 'Settings saved.'
      onSaved()
    })
  }
  function test() {
    void run(async () => {
      const [movie] = await request<{imdbID:string; Title:string; Year:string}[]>(
        '/omdb/search', 'POST', {query:'tt1375666', type:'movie', key:key.trim()}
      )
      if (movie?.imdbID !== 'tt1375666') throw Error('OMDb returned an unexpected result.')
      notice = `Connected to OMDb · ${movie.Title} (${movie.Year})`
    })
  }
</script>

{#if saved}
  <form class="card workflow preferences" onsubmit={save}>
    <h2>OMDb</h2>
    <p>{saved.omdbConfigured ? 'API key configured.' : 'No API key configured.'} A saved key is available to every session.</p>
    <label>OMDb API key
      <input type="password" bind:value={key} autocomplete="new-password" disabled={busy || removeKey}
        placeholder={saved.omdbConfigured ? 'Enter a new key to replace it' : 'Enter an API key'}/>
    </label>
    {#if saved.omdbConfigured}
      <label class="check"><input type="checkbox" bind:checked={removeKey} disabled={busy}/>Remove key on save</label>
    {/if}
    <button type="button" onclick={test} disabled={busy || removeKey || (!saved.omdbConfigured && !key.trim())}>Test connection</button>
    <fieldset disabled={busy}>
      <h2>TMDb artwork</h2>
      <p>Choose either provider from a title’s Artwork panel. TMDb offers galleries for both posters and wide thumbs.</p>
      <p>{saved.tmdbConfigured ? 'TMDb credential configured.' : 'No TMDb credential configured.'} Get a token from <a href="https://www.themoviedb.org/settings/api" target="_blank" rel="noreferrer">TMDb API settings</a>.</p>
      <label>TMDb API Read Access Token or API key
        <input type="password" bind:value={tmdbKey} autocomplete="new-password" disabled={removeTMDbKey}
          placeholder={saved.tmdbConfigured ? 'Enter a new credential to replace it' : 'Paste your TMDb token or v3 key'}/>
      </label>
      {#if saved.tmdbConfigured}
        <label class="check"><input type="checkbox" bind:checked={removeTMDbKey}/>Remove TMDb credential on save</label>
      {/if}
      <h2>Media storage</h2>
      <label>Local media directory<input bind:value={draft.localBase} required/></label>
      <label>Ignored files<input bind:value={draft.ignoredFiles} spellcheck="false" placeholder=".DS_Store"/></label>
      <p>Comma-separated filenames that never count as media, such as <code>.DS_Store</code> or <code>Thumbs.db</code>. A folder holding only these files is treated as empty and can be deleted from the Library.</p>
      {#if saved.localBase !== saved.activeLocalBase}
        <p>Restart required. The server is still using {saved.activeLocalBase}.</p>
      {:else}
        <p>Directory changes take effect after restarting the server.</p>
      {/if}
      <h2>Jellyfin destination</h2>
      <p>Movies are sent to <code>compressed/movie</code> under the Jellyfin library path. Leave the user blank to use your Mac’s SSH configuration.</p>
      <label>Jellyfin host<input bind:value={draft.jellyfinHost} spellcheck="false"/></label>
      <label>Jellyfin user<input bind:value={draft.jellyfinUser} spellcheck="false"/></label>
      <label>Jellyfin library path<input bind:value={draft.jellyfinBase} spellcheck="false"/></label>
    </fieldset>
    <button type="submit" class="primary" disabled={busy}>Save settings</button>
    {#if notice}<p role="status">{notice}</p>{/if}
    {#if error}<p class="error" role="alert">{error}</p>{/if}
  </form>
{:else if error}
  <p class="error" role="alert">{error}</p><button onclick={load}>Retry</button>
{:else}
  <p>Loading settings…</p>
{/if}
