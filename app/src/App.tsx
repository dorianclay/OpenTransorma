import { useEffect, useState } from 'react'
import * as api from './api'
import { AlbumPage, ArtistPage, GridPage, HomePage, SongPage, TaggedPage, fillsPage } from './browse'
import { LastfmToast } from './lastfm/LastfmToast'
import { useLibrary } from './library'
import type { Library } from './library'
import { usePersistentState } from './persist'
import { PlaylistPage } from './playlists/PlaylistPage'
import { PlaylistsPage } from './playlists/Panels'
import { SearchPage } from './search/SearchPage'
import { SettingsPage } from './settings/SettingsPage'
import { usePlayer } from './player'
import { useCoverChanges } from './browse/artwork'
import type { Player } from './player'
import type { Route } from './routes'
import { RouterProvider } from './router'
import { routePath, useRouter } from './routes'
import { ScrollPage } from './ScrollPage'
import { LibraryNotice, LibraryPrompt } from './shell/LibraryStatus'
import { NowPlayingSidebar } from './shell/NowPlaying'
import { PlayerNoticeToast } from './shell/PlayerNoticeToast'
import { QueueToast } from './shell/QueueToast'
import { isRightTab } from './shell/rightSidebar'
import { PlayerBar, PlaylistsSidebar, Tabs, TopBar } from './shell/Shell'
import { ItemMenus } from './menus/ItemMenus'
import { useMenuEvents } from './menus/webviewMenu'
import { useApplyTheme } from './theme'
import { UpdatePrompt } from './updates/UpdatePrompt'
import { FilesPage } from './views/FilesPage'
import { CratePage } from './crate/CratePage'
import { DropOverlay } from './import/ImportControls'
import { ImportPage } from './import/ImportPage'
import { useWindowDrop } from './import/stage'

const isBoolean = (v: unknown): v is boolean => typeof v === 'boolean'

export default function App() {
  return (
    <RouterProvider initial={{ view: 'files', folder: '' }}>
      <Shell />
    </RouterProvider>
  )
}

function Shell() {
  const { route } = useRouter()
  useApplyTheme()
  const player = usePlayer()
  useCoverChanges()
  useMenuEvents()
  const library = useLibrary()
  // Files dropped anywhere on the window go to the Import page.
  const dropping = useWindowDrop()
  const [coreVersion, setCoreVersion] = useState<string | null>(null)
  const [leftOpen, setLeftOpen] = usePersistentState('opentransorma.sidebar.left', true, isBoolean)
  const [rightOpen, setRightOpen] = usePersistentState('opentransorma.sidebar.right', true, isBoolean)
  const [rightTab, setRightTab] = usePersistentState('opentransorma.sidebar.right.tab', 'details', isRightTab)
  const queueShown = rightOpen && rightTab === 'queue'
  // The player bar's Queue button: show the Queue, or close the sidebar if it already does.
  const toggleQueue = () => {
    if (queueShown) return setRightOpen(false)
    setRightTab('queue')
    setRightOpen(true)
  }

  useEffect(() => {
    api.coreVersion().then(setCoreVersion, () => setCoreVersion(null))
  }, [])

  return (
    <div className="shell">
      <TopBar
        left={{ open: leftOpen, toggle: () => setLeftOpen((o) => !o) }}
        right={{ open: rightOpen, toggle: () => setRightOpen((o) => !o) }}
      />
      <div className="middle">
        <PlaylistsSidebar open={leftOpen} />
        <main className="main">
          <Tabs />
          <LibraryNotice status={library.status} />
          {/* Keyed by route so each page starts scrolled to the top (Back and Forward restore it: scroll.tsx). */}
          <ScrollPage className={route.view === 'files' || route.view === 'playlist' || fillsPage(route) ? 'page page-fill' : 'page scroll'} key={routePath(route)}>
            <View route={route} player={player} library={library} coreVersion={coreVersion} />
          </ScrollPage>
        </main>
        <NowPlayingSidebar player={player} open={rightOpen} tab={rightTab} onTab={setRightTab} />
      </div>
      <PlayerBar player={player} queueShown={queueShown} toggleQueue={toggleQueue} />
      <div className="toasts">
        <PlayerNoticeToast player={player} />
        <LastfmToast />
        <QueueToast player={player} />
      </div>
      <LibraryPrompt status={library.status} onLease={library.answerLease} onDivergence={library.answerDivergence} />
      <ItemMenus />
      <UpdatePrompt playing={player.status.state === 'playing'} />
      {dropping && <DropOverlay />}
    </div>
  )
}

function View({
  route,
  player,
  library,
  coreVersion,
}: {
  route: Route
  player: Player
  library: Library
  coreVersion: string | null
}) {
  switch (route.view) {
    case 'home':
      return <HomePage coreVersion={coreVersion} library={library} />
    case 'artists':
    case 'albums':
    case 'genres':
    case 'styles':
      return <GridPage grid={route.view} />
    case 'playlists':
      return <PlaylistsPage />
    case 'files':
      return <FilesPage folder={route.folder} song={route.song} library={library} player={player} />
    case 'crate':
      return <CratePage />
    case 'import':
      return <ImportPage library={library} />
    case 'artist':
      return <ArtistPage name={route.name} player={player} />
    case 'album':
      return <AlbumPage artist={route.artist} title={route.title} song={route.song} player={player} />
    case 'genre':
      return <TaggedPage kind="genre" name={route.name} player={player} />
    case 'style':
      return <TaggedPage kind="style" name={route.name} player={player} />
    case 'song':
      return <SongPage id={route.id} />
    case 'playlist':
      return <PlaylistPage id={route.id} player={player} />
    case 'search':
      return <SearchPage query={route.query} library={library} player={player} />
    case 'settings':
      return <SettingsPage />
  }
}
