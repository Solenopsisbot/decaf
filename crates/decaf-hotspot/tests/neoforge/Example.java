package fixture;
import net.minecraft.resources.Identifier;
import net.neoforged.api.distmarker.Dist;
import net.neoforged.bus.api.IEventBus;
import net.neoforged.bus.api.SubscribeEvent;
import net.neoforged.fml.ModContainer;
import net.neoforged.fml.InterModComms;
import net.neoforged.fml.InterModComms$IMCMessage;
import net.neoforged.fml.event.lifecycle.InterModEnqueueEvent;
import net.neoforged.fml.event.lifecycle.InterModProcessEvent;
import net.neoforged.fml.config.ModConfig$Type;
import net.neoforged.neoforge.common.ModConfigSpec$Builder;
import net.neoforged.fml.common.EventBusSubscriber;
import net.neoforged.fml.common.Mod;
import net.neoforged.fml.event.lifecycle.FMLCommonSetupEvent;
import net.neoforged.neoforge.registries.DeferredRegister;
import net.neoforged.neoforge.attachment.AttachmentType;
import net.neoforged.neoforge.registries.DeferredHolder;

@Mod("example")
@EventBusSubscriber(modid = "example")
public class Example {
    static DeferredRegister register;
    static ModContainer owner;
    static DeferredHolder holder;
    static AttachmentType attachment;

    public Example(IEventBus bus, ModContainer container, Dist dist) {
        if (container.getEventBus() != bus)
            throw new AssertionError("wrong loader injectables");
        var config = new ModConfigSpec$Builder();
        config.comment("Example option").define("enabled", true);
        container.registerConfig(ModConfig$Type.LOCAL, config.build());
        owner = container;
        register = DeferredRegister.create(Identifier.fromNamespaceAndPath("minecraft", "item"), "example");
        if (dist == Dist.DEDICATED_SERVER) register.register("dedicated_server_dist", Object::new);
        register.register(Nested.name(), Object::new);
        register.register(bus);
        var types = DeferredRegister.create(Identifier.fromNamespaceAndPath("neoforge", "attachment_types"), "example");
        holder = types.register("test_data", () -> {
            register.register("attachment_supplier", Object::new);
            return attachment = AttachmentType.builder(Object::new).build();
        });
        types.register(bus);
        bus.addListener(FMLCommonSetupEvent.class, (java.util.function.Consumer<FMLCommonSetupEvent>) this::setup);
    }

    private void setup(FMLCommonSetupEvent event) {
        if (attachment != null && holder.get() != attachment) throw new AssertionError("attachment was not bound");
        if (event.getContainer() != owner) throw new AssertionError("wrong event container");
        register.register("setup", Object::new);
        event.enqueueWork((Runnable) () -> register.register("deferred", Object::new));
    }

    @SubscribeEvent
    private static void enqueue(InterModEnqueueEvent event) {
        if (InterModComms.sendTo("missing", "test", Object::new)
                || !InterModComms.sendTo("example", "test", () -> attachment))
            throw new AssertionError("wrong IMC delivery status");
    }

    @SubscribeEvent
    private static void process(InterModProcessEvent event) {
        if (InterModComms.getMessages("example", key -> false).count() != 0)
            throw new AssertionError("unmatched message was delivered");
        var message = (InterModComms$IMCMessage) InterModComms.getMessages("example",
                key -> event.getContainer() == owner && "test".equals(key)).findFirst().orElseThrow();
        if (!"example".equals(message.senderModId()) || !"test".equals(message.method())
                || message.messageSupplier().get() != attachment || InterModComms.getMessages("example").count() != 0)
            throw new AssertionError("IMC queue was not drained exactly once");
        register.register("imc", Object::new);
    }

    @SubscribeEvent
    private static void subscriber(FMLCommonSetupEvent event) {
        register.register("subscriber", Object::new);
    }
}
