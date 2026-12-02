import AppKit
import Foundation

/// Cover-Cache: laedt ueber `GET /artwork/{ref}` (Kern proxyt Jellyfin mit Key)
/// und faellt auf `artwork_url` direkt zurueck. Fehlschlaege werden kurz gemerkt.
@MainActor
final class ArtworkCache {
    static let shared = ArtworkCache()

    private let cache = NSCache<NSString, NSImage>()
    private var failed: [String: Date] = [:]
    private var inflight: [String: Task<NSImage?, Never>] = [:]

    private init() {
        cache.countLimit = 400
    }

    func cached(ref: String, size: Int) -> NSImage? {
        cache.object(forKey: "\(ref)@\(size)" as NSString)
    }

    func image(ref: String, fallbackURL: String, size: Int, api: APIClient?) async -> NSImage? {
        guard !ref.isEmpty || !fallbackURL.isEmpty else { return nil }
        let key = "\(ref)@\(size)"
        if let img = cache.object(forKey: key as NSString) { return img }
        if let when = failed[key], Date().timeIntervalSince(when) < 60 { return nil }
        if let running = inflight[key] { return await running.value }

        let task = Task<NSImage?, Never> {
            if let api, !ref.isEmpty, let img = try? await api.artwork(ref: ref, size: size) {
                return img
            }
            guard let url = URL(string: fallbackURL), let scheme = url.scheme, scheme.hasPrefix("http") else {
                return nil
            }
            let result: (Data, URLResponse)? = try? await URLSession.shared.data(from: url)
            guard let result, (result.1 as? HTTPURLResponse)?.statusCode == 200 else { return nil }
            return NSImage(data: result.0)
        }
        inflight[key] = task
        let result = await task.value
        inflight[key] = nil
        if let result {
            cache.setObject(result, forKey: key as NSString)
        } else {
            failed[key] = Date()
        }
        return result
    }
}
