import AppKit
import Foundation
import MediaPlayer

/// Kontrollzentrum/Sperrbildschirm/Media-Tasten: `MPNowPlayingInfoCenter` +
/// `MPRemoteCommandCenter`. Wird vom AppStore bei jeder Zustandsaenderung
/// angestossen (`update`); Befehle gehen zurueck an den Store.
@MainActor
final class NowPlayingController {
    private weak var store: AppStore?
    private var artworkRef: String?
    private var artwork: MPMediaItemArtwork?
    private var registered = false

    func attach(to store: AppStore) {
        self.store = store
        registerCommands()
    }

    private func registerCommands() {
        guard !registered else { return }
        registered = true
        let cc = MPRemoteCommandCenter.shared()

        _ = cc.playCommand.addTarget { [weak self] _ in
            self?.dispatch { $0.play() }
            return .success
        }
        _ = cc.pauseCommand.addTarget { [weak self] _ in
            self?.dispatch { $0.pause() }
            return .success
        }
        _ = cc.togglePlayPauseCommand.addTarget { [weak self] _ in
            self?.dispatch { $0.togglePlay() }
            return .success
        }
        _ = cc.nextTrackCommand.addTarget { [weak self] _ in
            self?.dispatch { $0.next() }
            return .success
        }
        _ = cc.previousTrackCommand.addTarget { [weak self] _ in
            self?.dispatch { $0.previous() }
            return .success
        }
        _ = cc.stopCommand.addTarget { [weak self] _ in
            self?.dispatch { $0.stop() }
            return .success
        }
        _ = cc.changePlaybackPositionCommand.addTarget { [weak self] event in
            guard let e = event as? MPChangePlaybackPositionCommandEvent else { return .commandFailed }
            let t = e.positionTime
            self?.dispatch { $0.seek(to: t) }
            return .success
        }
        for cmd in [cc.playCommand, cc.pauseCommand, cc.togglePlayPauseCommand, cc.nextTrackCommand,
                    cc.previousTrackCommand, cc.stopCommand, cc.changePlaybackPositionCommand] {
            cmd.isEnabled = true
        }
    }

    /// Handler kommen evtl. nicht auf dem Main-Thread an.
    nonisolated private func dispatch(_ action: @escaping @MainActor (AppStore) -> Void) {
        Task { @MainActor [weak self] in
            guard let store = self?.store else { return }
            action(store)
        }
    }

    func update(positionOnly: Bool) {
        guard let store else { return }
        let center = MPNowPlayingInfoCenter.default()
        guard let track = store.track else {
            center.nowPlayingInfo = nil
            center.playbackState = .stopped
            return
        }
        let now = Date()
        var info = positionOnly ? (center.nowPlayingInfo ?? [:]) : [String: Any]()
        info[MPMediaItemPropertyTitle] = track.title
        info[MPMediaItemPropertyArtist] = track.artist
        info[MPMediaItemPropertyAlbumTitle] = track.album
        info[MPMediaItemPropertyPlaybackDuration] = store.duration
        info[MPNowPlayingInfoPropertyElapsedPlaybackTime] = store.position(at: now)
        info[MPNowPlayingInfoPropertyPlaybackRate] = store.isPlaying ? 1.0 : 0.0
        info[MPNowPlayingInfoPropertyMediaType] = MPNowPlayingInfoMediaType.audio.rawValue
        if artworkRef == track.ref, let artwork {
            info[MPMediaItemPropertyArtwork] = artwork
        } else if !positionOnly {
            loadArtwork(for: track)
        }
        center.nowPlayingInfo = info

        switch store.playState {
        case .playing: center.playbackState = .playing
        case .paused: center.playbackState = .paused
        case .loading: center.playbackState = .interrupted
        case .stopped: center.playbackState = .stopped
        }
    }

    private func loadArtwork(for track: Track) {
        let ref = track.ref
        artworkRef = ref
        artwork = nil
        Task { [weak self] in
            let api = self?.store?.api
            guard let img = await ArtworkCache.shared.image(ref: ref, fallbackURL: track.artworkURL,
                                                            size: 600, api: api)
                ?? AppResources.coverPlaceholder
            else { return }
            guard let self, self.artworkRef == ref else { return }
            let art = MPMediaItemArtwork(boundsSize: img.size) { _ in img }
            self.artwork = art
            let center = MPNowPlayingInfoCenter.default()
            var info = center.nowPlayingInfo ?? [:]
            info[MPMediaItemPropertyArtwork] = art
            center.nowPlayingInfo = info
        }
    }
}
