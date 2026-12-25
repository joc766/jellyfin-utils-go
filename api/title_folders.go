package main

import (
	"context"
	"errors"
	"sync"
	"time"
)

const titleFolderLifetime = 30 * time.Second

type titleFolderKey struct {
	kind, root, host, user string
}

type titleFolderSnapshot struct {
	titles  map[string]libraryTitle
	expires time.Time
}

type titleFolderLookup struct {
	done chan struct{}
	err  error
}

type titleFolderCache struct {
	mu         sync.Mutex
	generation uint64
	snapshots  map[titleFolderKey]titleFolderSnapshot
	lookups    map[titleFolderKey]*titleFolderLookup
}

func (c *titleFolderCache) invalidate() {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.snapshots = nil
	c.lookups = nil
	c.generation++
}

// Listings passed to the cache are merged before publication and thereafter read-only.
func (c *titleFolderCache) load(ctx context.Context, key titleFolderKey, fresh bool, read func() (map[string]libraryTitle, error)) (map[string]libraryTitle, bool, error) {
	for {
		if err := ctx.Err(); err != nil {
			return nil, false, err
		}
		c.mu.Lock()
		snapshot := c.snapshots[key]
		if !fresh && time.Now().Before(snapshot.expires) {
			c.mu.Unlock()
			return snapshot.titles, true, nil
		}
		if lookup := c.lookups[key]; lookup != nil {
			c.mu.Unlock()
			select {
			case <-ctx.Done():
				return nil, false, ctx.Err()
			case <-lookup.done:
				if errors.Is(lookup.err, context.Canceled) || errors.Is(lookup.err, context.DeadlineExceeded) {
					continue // A cancelled caller must not fail a live waiter.
				}
				if lookup.err != nil {
					return nil, false, lookup.err
				}
				fresh = false
				continue
			}
		}
		lookup := &titleFolderLookup{done: make(chan struct{})}
		if c.lookups == nil {
			c.lookups = make(map[titleFolderKey]*titleFolderLookup)
		}
		c.lookups[key] = lookup
		c.mu.Unlock()

		titles, err := read()
		mergeLibraryTitles(titles)
		c.mu.Lock()
		current := c.lookups[key] == lookup
		if current {
			delete(c.lookups, key)
			delete(c.snapshots, key)
			if err == nil {
				if c.snapshots == nil {
					c.snapshots = make(map[titleFolderKey]titleFolderSnapshot)
				}
				for key, snapshot := range c.snapshots {
					if !time.Now().Before(snapshot.expires) {
						delete(c.snapshots, key)
					}
				}
				c.snapshots[key] = titleFolderSnapshot{titles, time.Now().Add(titleFolderLifetime)}
			}
			lookup.err = err
		}
		close(lookup.done)
		c.mu.Unlock()
		if current {
			return titles, false, err
		}
		fresh = false
	}
}

func (s server) localTitleFolders(ctx context.Context, kind string, listing, fresh bool) (map[string]libraryTitle, bool, error) {
	if err := s.checkLocalLibraryRoot(); err != nil {
		return nil, false, err
	}
	cache := &s.catalog.titleFolders
	key := titleFolderKey{kind: kind, root: s.root}
	// A shelf read includes artwork and cleanup state, so compute it live. Share
	// its folder mappings with the inexpensive project lookup.
	if listing {
		cache.mu.Lock()
		generation, started := cache.generation, time.Now()
		cache.mu.Unlock()
		titles, err := s.localLibraryTitles(kind, true)
		if err != nil {
			return nil, false, err
		}
		mergeLibraryTitles(titles)
		cache.mu.Lock()
		if cache.generation == generation && cache.lookups[key] == nil &&
			!cache.snapshots[key].expires.After(started.Add(titleFolderLifetime)) {
			if cache.snapshots == nil {
				cache.snapshots = make(map[titleFolderKey]titleFolderSnapshot)
			}
			cache.snapshots[key] = titleFolderSnapshot{titles, time.Now().Add(titleFolderLifetime)}
		}
		cache.mu.Unlock()
		return titles, false, nil
	}
	return cache.load(ctx, key, fresh, func() (map[string]libraryTitle, error) {
		return s.localLibraryTitles(kind, false)
	})
}

func (s server) remoteTitleFolders(ctx context.Context, kind string, fresh bool) (map[string]libraryTitle, bool, error) {
	p, err := s.remoteLocation("")
	if err != nil {
		return nil, false, err
	}
	key := titleFolderKey{kind: kind, root: p.Destination, host: p.Host, user: p.User}
	return s.catalog.titleFolders.load(ctx, key, fresh, func() (map[string]libraryTitle, error) {
		return p.remoteLibraryTitles(ctx, kind)
	})
}
