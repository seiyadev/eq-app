// Simula al host de audio con los headers de Apple: valida la interfaz declarada en ffi.rs
#include <CoreAudio/AudioServerPlugIn.h>
#include <dispatch/dispatch.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define CHECK(condition)                                                          \
    do {                                                                          \
        if (!(condition)) {                                                       \
            fprintf(stderr, "Falla en línea %d: %s\n", __LINE__, #condition);     \
            exit(1);                                                              \
        }                                                                         \
    } while (0)

enum { FRAMES = 512 };

static UInt64 requested_change;
static dispatch_semaphore_t change_requested;
static AudioServerPlugInDriverRef driver;

static OSStatus properties_changed(AudioServerPlugInHostRef host, AudioObjectID object, UInt32 count,
                                   const AudioObjectPropertyAddress *addresses) {
    return 0;
}

static OSStatus request_change(AudioServerPlugInHostRef host, AudioObjectID device, UInt64 action, void *info) {
    requested_change = action;
    dispatch_semaphore_signal(change_requested);
    return 0;
}

static UInt32 get(AudioObjectID object, AudioObjectPropertySelector selector, AudioObjectPropertyScope scope,
                  UInt32 capacity, void *out) {
    AudioObjectPropertyAddress address = {selector, scope, kAudioObjectPropertyElementMain};
    UInt32 size = 0;
    CHECK((*driver)->GetPropertyData(driver, object, 0, &address, 0, NULL, capacity, &size, out) == 0);
    return size;
}

static void set(AudioObjectID object, AudioObjectPropertySelector selector, UInt32 size, const void *data) {
    AudioObjectPropertyAddress address = {selector, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
    CHECK((*driver)->SetPropertyData(driver, object, 0, &address, 0, NULL, size, data) == 0);
}

static void load(const char *path) {
    CFURLRef url = CFURLCreateFromFileSystemRepresentation(NULL, (const UInt8 *)path, strlen(path), true);
    CFPlugInRef plugin = CFPlugInCreate(NULL, url);
    CHECK(plugin);
    CFArrayRef factories = CFPlugInFindFactoriesForPlugInTypeInPlugIn(kAudioServerPlugInTypeUUID, plugin);
    CHECK(factories && CFArrayGetCount(factories) == 1);
    IUnknownVTbl **unknown =
        CFPlugInInstanceCreate(NULL, CFArrayGetValueAtIndex(factories, 0), kAudioServerPlugInTypeUUID);
    CHECK(unknown);
    CHECK((*unknown)->QueryInterface(unknown, CFUUIDGetUUIDBytes(kAudioServerPlugInDriverInterfaceUUID),
                                     (void **)&driver) == 0);
    CHECK(driver);
}

// Todo tamaño anunciado debe coincidir con lo entregado
static void check_sizes(void) {
    AudioObjectPropertySelector selectors[] = {
        kAudioObjectPropertyBaseClass,
        kAudioObjectPropertyClass,
        kAudioObjectPropertyOwner,
        kAudioObjectPropertyOwnedObjects,
        kAudioDevicePropertyStreams,
        kAudioObjectPropertyControlList,
        kAudioDevicePropertyAvailableNominalSampleRates,
        kAudioDevicePropertyPreferredChannelLayout,
        kAudioDevicePropertyPreferredChannelsForStereo,
        kAudioStreamPropertyVirtualFormat,
        kAudioStreamPropertyAvailablePhysicalFormats,
        kAudioLevelControlPropertyScalarValue,
        kAudioLevelControlPropertyDecibelRange,
        kAudioBooleanControlPropertyValue,
    };
    int found = 0;
    for (AudioObjectID object = 1; object <= 6; object++) {
        for (size_t i = 0; i < sizeof selectors / sizeof *selectors; i++) {
            AudioObjectPropertyAddress address = {selectors[i], kAudioObjectPropertyScopeOutput, 0};
            if (!(*driver)->HasProperty(driver, object, 0, &address)) continue;
            UInt8 data[1024];
            UInt32 expected = 0;
            CHECK((*driver)->GetPropertyDataSize(driver, object, 0, &address, 0, NULL, &expected) == 0);
            CHECK(get(object, selectors[i], address.mScope, sizeof data, data) == expected);
            found++;
        }
    }
    CHECK(found > 30);
}

static void check_uid(AudioObjectID device) {
    CFStringRef uid = NULL;
    get(device, kAudioDevicePropertyDeviceUID, kAudioObjectPropertyScopeGlobal, sizeof uid, &uid);
    CHECK(uid);
    AudioObjectPropertyAddress address = {kAudioPlugInPropertyTranslateUIDToDevice, kAudioObjectPropertyScopeGlobal, 0};
    AudioObjectID translated = 0;
    UInt32 size = 0;
    CHECK((*driver)->GetPropertyData(driver, kAudioObjectPlugInObject, 0, &address, sizeof uid, &uid,
                                     sizeof translated, &size, &translated) == 0);
    CHECK(translated == device);
    CFRelease(uid);
}

// El cambio se pide al host y solo después se aplica
static void check_sample_rate(AudioObjectID device) {
    Float64 rate = 96000;
    set(device, kAudioDevicePropertyNominalSampleRate, sizeof rate, &rate);
    CHECK(dispatch_semaphore_wait(change_requested, dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC)) == 0);
    CHECK(requested_change == 96000);
    CHECK((*driver)->PerformDeviceConfigurationChange(driver, device, requested_change, NULL) == 0);
    rate = 0;
    get(device, kAudioDevicePropertyNominalSampleRate, kAudioObjectPropertyScopeGlobal, sizeof rate, &rate);
    CHECK(rate == 96000);
}

// A volumen máximo, el segundo bloque (ya sin rampa) debe salir intacto
static void check_audio(AudioObjectID device) {
    AudioObjectID output, input, controls[2];
    get(device, kAudioDevicePropertyStreams, kAudioObjectPropertyScopeOutput, sizeof output, &output);
    get(device, kAudioDevicePropertyStreams, kAudioObjectPropertyScopeInput, sizeof input, &input);
    get(device, kAudioObjectPropertyControlList, kAudioObjectPropertyScopeGlobal, sizeof controls, controls);
    Float32 volume = 1;
    set(controls[0], kAudioLevelControlPropertyScalarValue, sizeof volume, &volume);

    CHECK((*driver)->StartIO(driver, device, 1) == 0);
    for (int block = 0; block < 2; block++) {
        Float32 original[FRAMES * 2], written[FRAMES * 2], read[FRAMES * 2];
        for (int i = 0; i < FRAMES * 2; i++) original[i] = written[i] = (Float32)(i - FRAMES) / FRAMES;
        AudioServerPlugInIOCycleInfo cycle = {0};
        cycle.mInputTime.mSampleTime = cycle.mOutputTime.mSampleTime = block * FRAMES;
        CHECK((*driver)->DoIOOperation(driver, device, output, 1, kAudioServerPlugInIOOperationWriteMix, FRAMES,
                                       &cycle, written, NULL) == 0);
        CHECK((*driver)->DoIOOperation(driver, device, input, 1, kAudioServerPlugInIOOperationReadInput, FRAMES,
                                       &cycle, read, NULL) == 0);
        if (block == 1) CHECK(memcmp(original, read, sizeof read) == 0);
    }

    Float64 sample = -1;
    UInt64 host_time = 0, seed = 0;
    CHECK((*driver)->GetZeroTimeStamp(driver, device, 1, &sample, &host_time, &seed) == 0);
    CHECK(sample >= 0 && host_time > 0 && seed > 0);
    CHECK((*driver)->StopIO(driver, device, 1) == 0);
}

int main(int argc, char **argv) {
    CHECK(argc == 2);
    change_requested = dispatch_semaphore_create(0);
    load(argv[1]);
    AudioServerPlugInHostInterface host = {
        .PropertiesChanged = properties_changed,
        .RequestDeviceConfigurationChange = request_change,
    };
    CHECK((*driver)->Initialize(driver, &host) == 0);

    AudioObjectID device = 0;
    get(kAudioObjectPlugInObject, kAudioPlugInPropertyDeviceList, kAudioObjectPropertyScopeGlobal, sizeof device,
        &device);
    CHECK(device);
    check_sizes();
    check_uid(device);
    check_sample_rate(device);
    check_audio(device);
    puts("Driver correcto");
    return 0;
}
