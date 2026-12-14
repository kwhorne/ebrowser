// Tidy Tabs' on-device model (Cra's TidyTabsModel): Apple Intelligence through FoundationModels,
// which only Swift can call. ebrowser's Rust asks it through these C functions; everything else
// (the prompt, fitting it, what to do with the answer) is ebrowser-core's tidy_tabs.
//
// The answer's shape is built at run time (DynamicGenerationSchema): the @Generable macro Cra uses
// needs Xcode's macro plugin, which the Command Line Tools don't have.

import Foundation
#if canImport(FoundationModels)
import FoundationModels
#endif

public typealias EbrowserTidyCallback = @convention(c) (UnsafeMutableRawPointer?, Int32, UnsafePointer<CChar>?) -> Void

/// 0 available, 1 Apple Intelligence off, 2 the model isn't ready yet, 3 this Mac can't run it,
/// 4 unavailable for another reason, 5 macOS older than 26.
@_cdecl("ebrowser_tidy_status")
public func ebrowserTidyStatus() -> Int32 {
    #if canImport(FoundationModels)
    if #available(macOS 26.0, *) {
        switch SystemLanguageModel.default.availability {
        case .available: return 0
        case .unavailable(.appleIntelligenceNotEnabled): return 1
        case .unavailable(.modelNotReady): return 2
        case .unavailable(.deviceNotEligible): return 3
        case .unavailable: return 4
        }
    }
    #endif
    return 5
}

/// The model's context, in tokens (0 without it).
@_cdecl("ebrowser_tidy_context_size")
public func ebrowserTidyContextSize() -> Int32 {
    #if canImport(FoundationModels)
    if #available(macOS 26.0, *) { return Int32(clamping: SystemLanguageModel.default.contextSize) }
    #endif
    return 0
}

/// The prompt's budget in bytes: 8192 from macOS 26.4, 2304 before.
@_cdecl("ebrowser_tidy_prompt_limit")
public func ebrowserTidyPromptLimit() -> Int32 {
    #if canImport(FoundationModels)
    if #available(macOS 26.4, *) { return 8192 }
    #endif
    return 2304
}

/// Asks the model for a group name per tab. `callback(context, status, json)` comes once, on some
/// thread: status 0 with the answer's JSON ({"assignments":[{"tab":0,"group":"…"}…]}), 1 the model
/// is unavailable, 2 the request is too long for its context, 3 it failed.
@_cdecl("ebrowser_tidy_respond")
public func ebrowserTidyRespond(_ instructions: UnsafePointer<CChar>, _ prompt: UnsafePointer<CChar>, _ responseTokens: Int32,
                                _ context: UnsafeMutableRawPointer?, _ callback: EbrowserTidyCallback) {
    let instructions = String(cString: instructions)
    let prompt = String(cString: prompt)
    let box = ContextBox(context)
    #if canImport(FoundationModels)
    if #available(macOS 26.0, *) {
        Task.detached {
            let model = SystemLanguageModel.default
            guard model.availability == .available else { return callback(box.pointer, 1, nil) }
            do {
                let assignment = DynamicGenerationSchema(name: "TidyAssignment", properties: [
                    .init(name: "tab", description: "The tab's id", schema: .init(type: Int.self)),
                    .init(name: "group",
                          description: "The name of the tab's group: the topic, trip, task or project it shares with other tabs, in one to three words",
                          schema: .init(type: String.self)),
                ])
                let answer = DynamicGenerationSchema(name: "TidyAnswer", properties: [
                    .init(name: "assignments", description: "One assignment for every tab, in the tabs' order",
                          schema: .init(arrayOf: .init(referenceTo: "TidyAssignment"))),
                ])
                let schema = try GenerationSchema(root: answer, dependencies: [assignment])
                let session = LanguageModelSession(model: model, instructions: instructions)
                let response = try await session.respond(to: prompt, schema: schema,
                                                         options: GenerationOptions(sampling: .greedy,
                                                                                    maximumResponseTokens: Int(responseTokens)))
                response.content.jsonString.withCString { callback(box.pointer, 0, $0) }
            } catch LanguageModelSession.GenerationError.exceededContextWindowSize {
                callback(box.pointer, 2, nil)
            } catch {
                callback(box.pointer, 3, nil)
            }
        }
        return
    }
    #endif
    callback(box.pointer, 1, nil)
}

/// The caller's pointer, carried to the task: only the callback uses it.
private final class ContextBox: @unchecked Sendable {
    let pointer: UnsafeMutableRawPointer?
    init(_ pointer: UnsafeMutableRawPointer?) { self.pointer = pointer }
}
