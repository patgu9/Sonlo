import Darwin
import Foundation
import SonloXVCCore

// Isolate binary SXVC stdout immediately before any CoreML/Metal framework call can write to stdout.
let binaryOutFD = SXVCIO.isolateBinaryStdout()
defer { _ = Darwin.close(binaryOutFD) }

var acousticRel = "xvc_acoustic_fp32.mlmodelc"
var mainRel = "xvc_main_fp16.mlmodelc"
var speakerRel = "xvc_eres2net_fp16.mlmodelc"
var adapterMode = "coreml"

let args = CommandLine.arguments
var i = 1
while i < args.count {
    switch args[i] {
    case "--acoustic" where i + 1 < args.count:
        acousticRel = args[i + 1]
        i += 2
    case "--main" where i + 1 < args.count:
        mainRel = args[i + 1]
        i += 2
    case "--speaker" where i + 1 < args.count:
        speakerRel = args[i + 1]
        i += 2
    case "--adapter" where i + 1 < args.count:
        adapterMode = args[i + 1]
        i += 2
    case "--model-dir" where i + 1 < args.count:
        // Verified root is passed in both CLI args and LOAD_MODEL JSON payload.
        i += 2
    default:
        i += 1
    }
}

let adapter: any XVCModelAdapter = adapterMode == "identity"
    ? XVCIdentityAdapter()
    : XVCCoreMLAdapter(spec: XVCCoreMLModelSpec(
        acousticRelPath: acousticRel,
        mainRelPath: mainRel,
        speakerRelPath: speakerRel
    ))

XVCWorker.serve(adapter: adapter, inputFD: STDIN_FILENO, outputFD: binaryOutFD)
