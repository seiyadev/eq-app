// Simula al host de audio con los headers de Apple: valida la interfaz declarada en ffi.rs
#include <CoreAudio/AudioServerPlugIn.h>
#include <dispatch/dispatch.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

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
    for (AudioObjectID object = 1; object <= 5; object++) {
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
    CHECK(found > 25);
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

static void check_io(AudioObjectID device) {
    AudioObjectID output = 0;
    CHECK(get(device, kAudioDevicePropertyStreams, kAudioObjectPropertyScopeOutput, sizeof output, &output) ==
          sizeof output);
    // Sin entradas: macOS no debe tratarla como un micrófono
    AudioObjectID input = 0;
    CHECK(get(device, kAudioDevicePropertyStreams, kAudioObjectPropertyScopeInput, sizeof input, &input) == 0);

    CHECK((*driver)->StartIO(driver, device, 1) == 0);
    Float32 samples[FRAMES * 2] = {0};
    AudioServerPlugInIOCycleInfo cycle = {0};
    CHECK((*driver)->DoIOOperation(driver, device, output, 1, kAudioServerPlugInIOOperationWriteMix, FRAMES, &cycle,
                                   samples, NULL) == 0);
    Float64 sample = -1;
    UInt64 host_time = 0, seed = 0;
    CHECK((*driver)->GetZeroTimeStamp(driver, device, 1, &sample, &host_time, &seed) == 0);
    CHECK(sample >= 0 && host_time > 0 && seed > 0);
    CHECK((*driver)->StopIO(driver, device, 1) == 0);
}

static UInt32 is_hidden(AudioObjectID device) {
    UInt32 hidden = 0;
    get(device, kAudioDevicePropertyIsHidden, kAudioObjectPropertyScopeGlobal, sizeof hidden, &hidden);
    return hidden;
}

static void add(AudioObjectID device, UInt32 client, pid_t pid) {
    AudioServerPlugInClientInfo info = {.mClientID = client, .mProcessID = pid};
    CHECK((*driver)->AddDeviceClient(driver, device, &info) == 0);
}

static void drop(AudioObjectID device, UInt32 client, pid_t pid) {
    AudioServerPlugInClientInfo info = {.mClientID = client, .mProcessID = pid};
    CHECK((*driver)->RemoveDeviceClient(driver, device, &info) == 0);
}

// La salida solo es visible mientras viva el proceso que la reclamó
static void check_owner(AudioObjectID device) {
    enum { APP = 100, OTHER = 200, GRACE_US = 1300000 };
    AudioObjectPropertyAddress address = {'eqow', kAudioObjectPropertyScopeGlobal, 0};
    CFStringRef value = CFSTR("1");
    CHECK(is_hidden(device));
    add(device, 1, APP);
    add(device, 2, OTHER);
    CHECK((*driver)->SetPropertyData(driver, device, APP, &address, 0, NULL, sizeof value, &value) == 0);
    CHECK(!is_hidden(device));

    // Cerrar uno de sus clientes, o cerrar otra app, no la oculta
    add(device, 3, APP);
    drop(device, 3, APP);
    drop(device, 2, OTHER);
    // Un cambio de frecuencia quita y repone a todos
    drop(device, 1, APP);
    add(device, 4, APP);
    usleep(GRACE_US);
    CHECK(!is_hidden(device));

    drop(device, 4, APP);
    usleep(GRACE_US);
    CHECK(is_hidden(device));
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
    check_owner(device);
    check_sample_rate(device);
    check_io(device);
    puts("Driver correcto");
    return 0;
}
