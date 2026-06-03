struct ArchIfImpl;

const _: ArchIfImpl = ArchIfImpl;

pub(super) fn init_platform_irq_injector() {
    ax_plat_loongarch64_qemu_virt::irq::register_virtual_irq_injector(
        crate::hal::arch::inject_passthrough_interrupt,
    );
    std::os::arceos::modules::ax_hal::irq::set_enable(
        ax_plat_loongarch64_qemu_virt::config::devices::EIOINTC_IRQ,
        true,
    );
}

pub(super) fn init_guest_irq_routes(
    vm_id: usize,
    vcpu_id: usize,
    routes: &[crate::vmm::fdt::LoongArchGuestIrqRoute],
) {
    for route in routes {
        ax_plat_loongarch64_qemu_virt::irq::register_guest_irq_route(
            route.physical_irq,
            vm_id,
            vcpu_id,
            route.guest_vector,
        );
    }
    ax_plat_loongarch64_qemu_virt::irq::log_guest_irq_routes("after route init");
}

#[axvisor_api::api_impl]
impl axvisor_api::arch::ArchIf for ArchIfImpl {}
