// Minimal offline Audio Unit (v2) host for rendering reference files.
//
// Loads an AU effect straight from a .component bundle (no installation
// needed), so it can render through plugins like the reference without a DAW.
//
//   auhost params <bundle.component>
//   auhost state  <bundle.component> <out.plist>
//   auhost render <bundle.component> <in.wav> <out.wav> [state=FILE] [preset=N] [ID=VALUE ...]
//
// Build (x86_64 for Intel-only plugins; runs under Rosetta):
//   clang -arch x86_64 -O2 -o auhost auhost.c \
//     -framework AudioToolbox -framework CoreFoundation -framework CoreAudio

#include <AudioToolbox/AudioToolbox.h>
#include <CoreFoundation/CoreFoundation.h>
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define CHECK(expr)                                                          \
    do {                                                                     \
        OSStatus _e = (expr);                                                \
        if (_e != noErr) {                                                   \
            fprintf(stderr, "error %d at %s:%d: %s\n", (int)_e, __FILE__,     \
                    __LINE__, #expr);                                        \
            exit(1);                                                         \
        }                                                                    \
    } while (0)

static const UInt32 kBlock = 512;

static OSType fourcc(CFStringRef s) {
    char b[8] = {0};
    CFStringGetCString(s, b, sizeof b, kCFStringEncodingMacRoman);
    return ((OSType)b[0] << 24) | ((OSType)b[1] << 16) | ((OSType)b[2] << 8) | (OSType)b[3];
}

// Register the bundle's first AudioComponent and return an instance.
static AudioUnit load(const char *bundle_path) {
    CFURLRef url = CFURLCreateFromFileSystemRepresentation(
        NULL, (const UInt8 *)bundle_path, strlen(bundle_path), true);
    CFBundleRef bundle = CFBundleCreate(NULL, url);
    if (!bundle) { fprintf(stderr, "cannot open bundle %s\n", bundle_path); exit(1); }

    CFArrayRef comps = CFBundleGetValueForInfoDictionaryKey(bundle, CFSTR("AudioComponents"));
    if (!comps || CFArrayGetCount(comps) == 0) { fprintf(stderr, "no AudioComponents\n"); exit(1); }
    CFDictionaryRef c = CFArrayGetValueAtIndex(comps, 0);

    AudioComponentDescription desc = {0};
    desc.componentType = fourcc(CFDictionaryGetValue(c, CFSTR("type")));
    desc.componentSubType = fourcc(CFDictionaryGetValue(c, CFSTR("subtype")));
    desc.componentManufacturer = fourcc(CFDictionaryGetValue(c, CFSTR("manufacturer")));
    CFStringRef name = CFDictionaryGetValue(c, CFSTR("name"));
    CFStringRef factory_name = CFDictionaryGetValue(c, CFSTR("factoryFunction"));
    SInt32 version = 0;
    CFNumberGetValue(CFDictionaryGetValue(c, CFSTR("version")), kCFNumberSInt32Type, &version);

    if (!CFBundleLoadExecutable(bundle)) { fprintf(stderr, "cannot load executable\n"); exit(1); }
    AudioComponentFactoryFunction factory =
        (AudioComponentFactoryFunction)CFBundleGetFunctionPointerForName(bundle, factory_name);
    if (!factory) { fprintf(stderr, "factory function not found\n"); exit(1); }

    // Register under a private manufacturer code so it never collides with
    // (or resolves to) a system-installed copy of the same plugin.
    desc.componentManufacturer = 'Hst0';
    AudioComponent comp = AudioComponentRegister(&desc, name, (UInt32)version, factory);
    if (!comp) { fprintf(stderr, "AudioComponentRegister failed\n"); exit(1); }
    AudioUnit au;
    CHECK(AudioComponentInstanceNew(comp, &au));
    return au;
}

static void print_params(AudioUnit au) {
    UInt32 size = 0;
    if (AudioUnitGetPropertyInfo(au, kAudioUnitProperty_ParameterList,
                                 kAudioUnitScope_Global, 0, &size, NULL) != noErr) size = 0;
    UInt32 n = size / sizeof(AudioUnitParameterID);
    AudioUnitParameterID *ids = malloc(size ? size : 1);
    if (n) CHECK(AudioUnitGetProperty(au, kAudioUnitProperty_ParameterList,
                                      kAudioUnitScope_Global, 0, ids, &size));
    printf("%u parameters:\n", n);
    for (UInt32 i = 0; i < n; i++) {
        AudioUnitParameterInfo info;
        UInt32 isz = sizeof info;
        if (AudioUnitGetProperty(au, kAudioUnitProperty_ParameterInfo,
                                 kAudioUnitScope_Global, ids[i], &info, &isz) != noErr) continue;
        char name[256] = {0};
        if (info.cfNameString) CFStringGetCString(info.cfNameString, name, sizeof name, kCFStringEncodingUTF8);
        else strncpy(name, info.name, sizeof name - 1);
        AudioUnitParameterValue cur = 0;
        AudioUnitGetParameter(au, ids[i], kAudioUnitScope_Global, 0, &cur);
        printf("  id=%-6u %-32s min=%-8g max=%-8g default=%-8g current=%-8g unit=%u\n",
               ids[i], name, info.minValue, info.maxValue, info.defaultValue, cur, info.unit);

        CFArrayRef strings = NULL;
        UInt32 ssz = sizeof strings;
        if (AudioUnitGetProperty(au, kAudioUnitProperty_ParameterValueStrings,
                                 kAudioUnitScope_Global, ids[i], &strings, &ssz) == noErr && strings) {
            for (CFIndex k = 0; k < CFArrayGetCount(strings); k++) {
                char v[128] = {0};
                CFStringGetCString(CFArrayGetValueAtIndex(strings, k), v, sizeof v, kCFStringEncodingUTF8);
                printf("        %ld = %s\n", (long)k + (long)info.minValue, v);
            }
            CFRelease(strings);
        }
    }
    free(ids);

    CFArrayRef presets = NULL;
    UInt32 psz = sizeof presets;
    if (AudioUnitGetProperty(au, kAudioUnitProperty_FactoryPresets,
                             kAudioUnitScope_Global, 0, &presets, &psz) == noErr && presets) {
        printf("%ld factory presets:\n", (long)CFArrayGetCount(presets));
        for (CFIndex k = 0; k < CFArrayGetCount(presets); k++) {
            const AUPreset *p = CFArrayGetValueAtIndex(presets, k);
            char v[256] = {0};
            if (p->presetName) CFStringGetCString(p->presetName, v, sizeof v, kCFStringEncodingUTF8);
            printf("  preset=%d  %s\n", (int)p->presetNumber, v);
        }
        CFRelease(presets);
    } else {
        printf("no factory presets\n");
    }
}

// ---- state (kAudioUnitProperty_ClassInfo) ----------------------------------
// The full plugin state as a property list. JUCE plugins put their private
// state in the "jucePluginState" data entry; plugins without host-visible
// parameters (like the reference) can only be configured this way.

static void save_state(AudioUnit au, const char *path) {
    CFPropertyListRef plist = NULL;
    UInt32 sz = sizeof plist;
    CHECK(AudioUnitGetProperty(au, kAudioUnitProperty_ClassInfo, kAudioUnitScope_Global, 0, &plist, &sz));
    CFDataRef xml = CFPropertyListCreateData(NULL, plist, kCFPropertyListXMLFormat_v1_0, 0, NULL);
    FILE *f = fopen(path, "wb");
    if (!f) { fprintf(stderr, "cannot write %s\n", path); exit(1); }
    fwrite(CFDataGetBytePtr(xml), 1, CFDataGetLength(xml), f);
    fclose(f);
    fprintf(stderr, "wrote state to %s\n", path);
}

static void load_state(AudioUnit au, const char *path) {
    FILE *f = fopen(path, "rb");
    if (!f) { fprintf(stderr, "cannot read %s\n", path); exit(1); }
    fseek(f, 0, SEEK_END);
    long len = ftell(f);
    fseek(f, 0, SEEK_SET);
    UInt8 *bytes = malloc(len);
    fread(bytes, 1, len, f);
    fclose(f);
    CFDataRef data = CFDataCreate(NULL, bytes, len);
    free(bytes);
    CFPropertyListRef plist = CFPropertyListCreateWithData(NULL, data, kCFPropertyListMutableContainers, NULL, NULL);
    if (!plist) { fprintf(stderr, "%s is not a property list\n", path); exit(1); }
    // Audio Units reject a state whose type/subtype/manufacturer differ from
    // their own. The component is registered under a private manufacturer
    // code (see load()), so rewrite it to match states saved by a real host.
    AudioComponentDescription desc;
    if (AudioComponentGetDescription(AudioComponentInstanceGetComponent(au), &desc) == noErr &&
        CFGetTypeID(plist) == CFDictionaryGetTypeID()) {
        SInt32 manu = (SInt32)desc.componentManufacturer;
        CFNumberRef n = CFNumberCreate(NULL, kCFNumberSInt32Type, &manu);
        CFDictionarySetValue((CFMutableDictionaryRef)plist, CFSTR("manufacturer"), n);
        CFRelease(n);
    }
    CHECK(AudioUnitSetProperty(au, kAudioUnitProperty_ClassInfo, kAudioUnitScope_Global, 0, &plist, sizeof plist));
}

// ---- rendering ------------------------------------------------------------

typedef struct {
    float *in[2];
    UInt64 frames;
    UInt64 pos;
    UInt32 channels;
} Source;

static OSStatus input_cb(void *ref, AudioUnitRenderActionFlags *flags,
                         const AudioTimeStamp *ts, UInt32 bus, UInt32 n,
                         AudioBufferList *io) {
    (void)flags; (void)ts; (void)bus;
    Source *s = ref;
    for (UInt32 ch = 0; ch < io->mNumberBuffers; ch++) {
        float *dst = io->mBuffers[ch].mData;
        float *src = s->in[ch < s->channels ? ch : 0];
        for (UInt32 i = 0; i < n; i++) {
            UInt64 p = s->pos + i;
            dst[i] = p < s->frames ? src[p] : 0.0f;
        }
    }
    s->pos += n;
    return noErr;
}

static AudioStreamBasicDescription float_format(double sr, UInt32 ch) {
    AudioStreamBasicDescription f = {0};
    f.mSampleRate = sr;
    f.mFormatID = kAudioFormatLinearPCM;
    f.mFormatFlags = kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked | kAudioFormatFlagIsNonInterleaved;
    f.mBitsPerChannel = 32;
    f.mChannelsPerFrame = ch;
    f.mFramesPerPacket = 1;
    f.mBytesPerFrame = 4;
    f.mBytesPerPacket = 4;
    return f;
}

static AudioBufferList *alloc_abl(UInt32 ch, UInt32 frames) {
    AudioBufferList *abl = malloc(sizeof(AudioBufferList) + sizeof(AudioBuffer) * ch);
    abl->mNumberBuffers = ch;
    for (UInt32 i = 0; i < ch; i++) {
        abl->mBuffers[i].mNumberChannels = 1;
        abl->mBuffers[i].mDataByteSize = frames * 4;
        abl->mBuffers[i].mData = calloc(frames, 4);
    }
    return abl;
}

static void render(AudioUnit au, const char *in_path, const char *out_path, int argc, char **argv) {
    // Read the whole input as float, up to two channels.
    CFURLRef in_url = CFURLCreateFromFileSystemRepresentation(NULL, (const UInt8 *)in_path, strlen(in_path), false);
    ExtAudioFileRef in;
    CHECK(ExtAudioFileOpenURL(in_url, &in));
    AudioStreamBasicDescription file_fmt;
    UInt32 sz = sizeof file_fmt;
    CHECK(ExtAudioFileGetProperty(in, kExtAudioFileProperty_FileDataFormat, &sz, &file_fmt));
    SInt64 frames = 0;
    sz = sizeof frames;
    CHECK(ExtAudioFileGetProperty(in, kExtAudioFileProperty_FileLengthFrames, &sz, &frames));
    double sr = file_fmt.mSampleRate;
    UInt32 in_ch = file_fmt.mChannelsPerFrame > 2 ? 2 : file_fmt.mChannelsPerFrame;
    AudioStreamBasicDescription in_client = float_format(sr, in_ch);
    CHECK(ExtAudioFileSetProperty(in, kExtAudioFileProperty_ClientDataFormat, sizeof in_client, &in_client));
    AudioBufferList *whole = alloc_abl(in_ch, (UInt32)frames);
    UInt32 read = (UInt32)frames;
    CHECK(ExtAudioFileRead(in, &read, whole));
    ExtAudioFileDispose(in);

    Source src = {{whole->mBuffers[0].mData, whole->mBuffers[in_ch > 1 ? 1 : 0].mData},
                  read, 0, in_ch};

    // Configure the AU: stereo float in/out at the file's rate.
    UInt32 ch = 2;
    AudioStreamBasicDescription fmt = float_format(sr, ch);
    CHECK(AudioUnitSetProperty(au, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Input, 0, &fmt, sizeof fmt));
    CHECK(AudioUnitSetProperty(au, kAudioUnitProperty_StreamFormat, kAudioUnitScope_Output, 0, &fmt, sizeof fmt));
    UInt32 max_frames = kBlock;
    AudioUnitSetProperty(au, kAudioUnitProperty_MaximumFramesPerSlice, kAudioUnitScope_Global, 0, &max_frames, sizeof max_frames);
    UInt32 offline = 1;
    AudioUnitSetProperty(au, kAudioUnitProperty_OfflineRender, kAudioUnitScope_Global, 0, &offline, sizeof offline);
    AURenderCallbackStruct cb = {input_cb, &src};
    CHECK(AudioUnitSetProperty(au, kAudioUnitProperty_SetRenderCallback, kAudioUnitScope_Input, 0, &cb, sizeof cb));
    CHECK(AudioUnitInitialize(au));

    // Saved state first, then preset, then individual parameter overrides.
    for (int i = 0; i < argc; i++) {
        if (strncmp(argv[i], "state=", 6) == 0) {
            load_state(au, argv[i] + 6);
            fprintf(stderr, "state %s\n", argv[i] + 6);
        }
    }
    for (int i = 0; i < argc; i++) {
        if (strncmp(argv[i], "preset=", 7) == 0) {
            AUPreset p = {atoi(argv[i] + 7), NULL};
            CHECK(AudioUnitSetProperty(au, kAudioUnitProperty_PresentPreset, kAudioUnitScope_Global, 0, &p, sizeof p));
            fprintf(stderr, "preset %d\n", (int)p.presetNumber);
        }
    }
    for (int i = 0; i < argc; i++) {
        char *eq = strchr(argv[i], '=');
        if (!eq || strncmp(argv[i], "preset=", 7) == 0 || strncmp(argv[i], "state=", 6) == 0) continue;
        AudioUnitParameterID id = (AudioUnitParameterID)strtoul(argv[i], NULL, 10);
        float v = strtof(eq + 1, NULL);
        CHECK(AudioUnitSetParameter(au, id, kAudioUnitScope_Global, 0, v, 0));
        fprintf(stderr, "param %u = %g\n", id, v);
    }

    Float64 latency_s = 0, tail_s = 0;
    sz = sizeof latency_s;
    AudioUnitGetProperty(au, kAudioUnitProperty_Latency, kAudioUnitScope_Global, 0, &latency_s, &sz);
    sz = sizeof tail_s;
    AudioUnitGetProperty(au, kAudioUnitProperty_TailTime, kAudioUnitScope_Global, 0, &tail_s, &sz);
    UInt64 latency = (UInt64)(latency_s * sr + 0.5);
    if (tail_s > 2.0) tail_s = 2.0;
    UInt64 total = read + latency + (UInt64)((tail_s + 0.25) * sr);
    fprintf(stderr, "sr=%g frames=%u latency=%llu samples tail=%.3fs\n", sr, read, latency, tail_s);

    // Render, dropping the first `latency` frames so output aligns with input.
    CFURLRef out_url = CFURLCreateFromFileSystemRepresentation(NULL, (const UInt8 *)out_path, strlen(out_path), false);
    AudioStreamBasicDescription out_file = {0};
    out_file.mSampleRate = sr;
    out_file.mFormatID = kAudioFormatLinearPCM;
    out_file.mFormatFlags = kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked;
    out_file.mBitsPerChannel = 32;
    out_file.mChannelsPerFrame = ch;
    out_file.mFramesPerPacket = 1;
    out_file.mBytesPerFrame = 4 * ch;
    out_file.mBytesPerPacket = 4 * ch;
    ExtAudioFileRef out;
    CHECK(ExtAudioFileCreateWithURL(out_url, kAudioFileWAVEType, &out_file, NULL, kAudioFileFlags_EraseFile, &out));
    CHECK(ExtAudioFileSetProperty(out, kExtAudioFileProperty_ClientDataFormat, sizeof fmt, &fmt));

    AudioBufferList *buf = alloc_abl(ch, kBlock);
    AudioTimeStamp ts = {0};
    ts.mFlags = kAudioTimeStampSampleTimeValid;
    UInt64 done = 0, skipped = 0;
    double peak = 0;
    while (done < total) {
        UInt32 n = kBlock;
        for (UInt32 c = 0; c < ch; c++) buf->mBuffers[c].mDataByteSize = n * 4;
        AudioUnitRenderActionFlags flags = 0;
        CHECK(AudioUnitRender(au, &flags, &ts, 0, n, buf));
        ts.mSampleTime += n;
        done += n;

        UInt32 offset = 0;
        if (skipped < latency) {
            UInt64 skip = latency - skipped;
            offset = skip >= n ? n : (UInt32)skip;
            skipped += offset;
        }
        UInt32 keep = n - offset;
        if (keep == 0) continue;
        AudioBufferList *view = alloc_abl(ch, 0);
        for (UInt32 c = 0; c < ch; c++) {
            free(view->mBuffers[c].mData);
            float *d = (float *)buf->mBuffers[c].mData + offset;
            for (UInt32 i = 0; i < keep; i++) if (fabs(d[i]) > peak) peak = fabs(d[i]);
            view->mBuffers[c].mData = d;
            view->mBuffers[c].mDataByteSize = keep * 4;
        }
        CHECK(ExtAudioFileWrite(out, keep, view));
        free(view);
    }
    ExtAudioFileDispose(out);
    fprintf(stderr, "wrote %s (peak %.1f dBFS)\n", out_path, peak > 0 ? 20 * log10(peak) : -999.0);
}

int main(int argc, char **argv) {
    if (argc >= 3 && strcmp(argv[1], "params") == 0) {
        AudioUnit au = load(argv[2]);
        print_params(au);
        return 0;
    }
    if (argc >= 4 && strcmp(argv[1], "state") == 0) {
        AudioUnit au = load(argv[2]);
        CHECK(AudioUnitInitialize(au));
        save_state(au, argv[3]);
        return 0;
    }
    if (argc >= 5 && strcmp(argv[1], "render") == 0) {
        AudioUnit au = load(argv[2]);
        render(au, argv[3], argv[4], argc - 5, argv + 5);
        return 0;
    }
    fprintf(stderr,
            "usage:\n  auhost params <bundle.component>\n"
            "  auhost state  <bundle.component> <out.plist>\n"
            "  auhost render <bundle.component> <in.wav> <out.wav> [state=FILE] [preset=N] [ID=VALUE ...]\n");
    return 2;
}
